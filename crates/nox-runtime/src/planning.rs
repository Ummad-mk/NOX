//! Phase 3 runtime: goal → design (manual paste) → approval → integration branch with stubs/tests →
//! decompose → accepted plan. Every state change is an event appended before its side effects run;
//! commands come from the pure reducer (`nox_core::step`) and are executed here.
//!
//! Crash safety: on every mutating entry point [`resume`] re-derives commands that a crash may have
//! left unexecuted (a missing planner request, unfinished provisioning) and executes them idempotently.

use crate::exit::*;
use nox_core::plan::LintConfig;
use nox_core::{step, State};
use nox_exec::{commit_scaffold, provision_branch, ProvisionError};
use nox_intel::planner::{
    self, DecomposeLimits, LintMsg, ManualPaste, Parsed, Planner, ProjectState,
};
use nox_protocol::*;
use nox_store::{atomic_write, ArtifactStore, Config, RunRow, Store};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Test-only fault injector: exit the process (code 137, like SIGKILL) right after appending an
/// event of this kind, to exercise crash recovery.
pub const FAULT_ENV: &str = "NOX_FAULT_EXIT_AFTER";

/// One output line: JSON for `--json`, text otherwise.
#[derive(Clone, Debug)]
pub struct Line {
    pub json: Value,
    pub human: String,
}

impl Line {
    pub fn new(json: Value, human: impl Into<String>) -> Line {
        Line {
            json,
            human: human.into(),
        }
    }
}

/// What a command produced: output lines + exit code (NOX spec 2.9).
#[derive(Clone, Debug)]
pub struct Report {
    pub code: i32,
    pub lines: Vec<Line>,
}

impl Report {
    pub fn new(code: i32, lines: Vec<Line>) -> Report {
        Report { code, lines }
    }
    pub fn error(code: i32, err: &str, message: impl Into<String>) -> Report {
        let message = message.into();
        Report::new(
            code,
            vec![Line::new(
                json!({"type":"error","code":err,"message":message}),
                format!("error: {message}"),
            )],
        )
    }
}

type R<T> = std::result::Result<T, Report>;

fn store_err(e: nox_store::StoreError) -> Report {
    Report::error(EX_UNEXPECTED, e.code(), e.to_string())
}

fn io_err(e: std::io::Error) -> Report {
    Report::error(EX_UNEXPECTED, "IO", e.to_string())
}

// ---------------------------------------------------------------- project + run

struct Project {
    root: PathBuf,
    store: Store,
    artifacts: ArtifactStore,
    config: Config,
}

impl Project {
    fn open(root: &Path) -> R<Project> {
        Self::open_with(root, false)
    }

    /// For commands that only read: no writer lock, so they work while `nox run` holds it.
    fn open_readonly(root: &Path) -> R<Project> {
        Self::open_with(root, true)
    }

    fn open_with(root: &Path, readonly: bool) -> R<Project> {
        let db = root.join(".nox").join("nox.db");
        if !db.exists() {
            return Err(Report::error(
                EX_USAGE,
                "NOT_INITIALIZED",
                "no .nox/ here; run `nox init` first",
            ));
        }
        let config = Config::load_project(root)
            .map_err(|e| Report::error(EX_VALIDATION, "CONFIG", e.to_string()))?;
        let store = if readonly {
            Store::open_readonly(&db)
        } else {
            Store::open_writer(&db)
        }
        .map_err(store_err)?;
        let artifacts = ArtifactStore::new(root.join(".nox").join("artifacts")).map_err(io_err)?;
        Ok(Project {
            root: root.to_path_buf(),
            store,
            artifacts,
            config,
        })
    }

    fn allowed_programs(&self) -> &[String] {
        &self.config.verification.allowed_programs
    }

    fn load_run(&self, run_id: i64) -> R<Run> {
        let events = self
            .store
            .events_since(run_id, 0, None)
            .map_err(store_err)?;
        let mut state = State::new(run_id);
        for e in &events {
            state = step(&state, e).0;
        }
        Ok(Run {
            id: run_id,
            state,
            events,
        })
    }

    fn latest_run(&self) -> R<Run> {
        let id = self.store.max_run_id().map_err(store_err)?;
        if id == 0 {
            return Err(Report::error(
                EX_USAGE,
                "NO_RUN",
                "no run yet; start one with `nox plan \"<goal>\"`",
            ));
        }
        self.load_run(id)
    }

    fn put_artifact(&self, bytes: &[u8], kind: &str) -> R<String> {
        self.artifacts.put(bytes, kind).map_err(store_err)
    }

    fn get_json<T: serde::de::DeserializeOwned>(&self, hash: &str) -> R<T> {
        let bytes = self.artifacts.get(hash).map_err(store_err)?;
        serde_json::from_slice(&bytes)
            .map_err(|e| Report::error(EX_UNEXPECTED, "ARTIFACT_CORRUPT", e.to_string()))
    }

    /// Append events as one atomic batch, fold them through the reducer, return its commands.
    fn emit(
        &mut self,
        run: &mut Run,
        batch: Vec<(Option<String>, EventPayload)>,
    ) -> R<Vec<Command>> {
        let ts = nox_store::now_rfc3339_ms();
        let new: Vec<NewEvent> = batch
            .iter()
            .map(|(task_id, payload)| NewEvent {
                run_id: run.id,
                ts: ts.clone(),
                task_id: task_id.clone(),
                attempt: None,
                candidate: None,
                payload: payload.clone(),
            })
            .collect();
        let seqs = self.store.append(new).map_err(store_err)?;
        self.store.flush().map_err(store_err)?;
        let mut cmds = Vec::new();
        for ((task_id, payload), seq) in batch.into_iter().zip(seqs) {
            let kind = payload.kind_str();
            let event = Event {
                seq,
                v: EVENT_VERSION,
                run_id: run.id,
                ts: ts.clone(),
                task_id,
                attempt: None,
                candidate: None,
                payload,
            };
            let (s, c) = step(&run.state, &event);
            run.state = s;
            run.events.push(event);
            cmds.extend(c);
            if std::env::var(FAULT_ENV).ok().as_deref() == Some(kind) {
                std::process::exit(137);
            }
        }
        Ok(cmds)
    }

    fn emit1(&mut self, run: &mut Run, payload: EventPayload) -> R<Vec<Command>> {
        self.emit(run, vec![(None, payload)])
    }

    /// Execute reducer commands until none are left. Phase 4+ commands (dispatch, merge, …) are left
    /// for `nox run`, which re-derives them from state.
    fn drive(&mut self, run: &mut Run, mut queue: Vec<Command>) -> R<Vec<Line>> {
        let mut lines = Vec::new();
        while !queue.is_empty() {
            let cmd = queue.remove(0);
            let more = match cmd {
                Command::CallPlanner {
                    request_id, kind, ..
                } => {
                    let (more, line) = self.call_planner(run, &request_id, kind)?;
                    lines.push(line);
                    more
                }
                Command::ProvisionIntegration { .. } => {
                    let (more, mut l) = self.provision(run)?;
                    lines.append(&mut l);
                    more
                }
                Command::ShowForApproval { design_artifact } => {
                    if self.config.planner.approve_design {
                        lines.push(Line::new(
                            json!({"type":"awaiting_approval","run_id":run.id,"design_artifact":design_artifact}),
                            "design is valid; review it with `nox approve` (or `nox reject --note \"…\"`)",
                        ));
                        vec![]
                    } else {
                        let v = run.approved_design_version();
                        self.emit1(
                            run,
                            EventPayload::DesignApproved {
                                design_version: v,
                                note: Some("auto: planner.approve_design = false".into()),
                            },
                        )?
                    }
                }
                Command::Notify { level, message } => {
                    lines.push(Line::new(
                        json!({"type":"notify","level":level,"message":message}),
                        format!("{level}: {message}"),
                    ));
                    vec![]
                }
                _ => vec![],
            };
            queue.extend(more);
        }
        Ok(lines)
    }

    fn call_planner(
        &mut self,
        run: &mut Run,
        request_id: &str,
        kind: PlannerKind,
    ) -> R<(Vec<Command>, Line)> {
        let prompt = match kind {
            PlannerKind::Design => {
                let st = project_state(&self.root, &run.goal());
                planner::render_design_prompt(&st, &run.rejection_notes())
            }
            PlannerKind::Decompose => {
                let design = self.approved_design(run)?;
                let limits = DecomposeLimits {
                    max_tasks: self.config.limits.max_tasks,
                    max_dependency_depth: self.config.limits.max_dependency_depth,
                    allowed_programs_count: self.allowed_programs().len(),
                };
                let agents = crate::subagents::resolve(&self.root, &self.config).planner_block(150);
                planner::render_decompose_prompt(
                    &design,
                    &limits,
                    self.allowed_programs(),
                    agents.as_deref(),
                )
            }
            other => {
                return Err(Report::error(
                    EX_UNEXPECTED,
                    "UNSUPPORTED",
                    format!("planner kind {other:?} is not available in this phase"),
                ))
            }
        };
        let pending = ManualPaste.request(request_id, kind, &prompt);
        let hash = self.put_artifact(pending.prompt.as_bytes(), "prompt")?;
        let path = planner::prompt_path(&self.root, request_id);
        atomic_write(&path, pending.prompt.as_bytes()).map_err(io_err)?;
        let payload = match kind {
            PlannerKind::Design => EventPayload::DesignRequested {
                request_id: request_id.into(),
                prompt_artifact: Some(hash),
                planner_kind: kind,
                prompt_version: Some(pending.prompt_template_version.clone()),
            },
            _ => EventPayload::PlanRequested {
                request_id: request_id.into(),
                prompt_artifact: Some(hash),
                planner_kind: kind,
                prompt_version: Some(pending.prompt_template_version.clone()),
            },
        };
        let cmds = self.emit1(run, payload)?;
        let line = prompt_line(run.id, request_id, kind, &path);
        Ok((cmds, line))
    }

    /// `ProvisionIntegration`: branch + worktree → `IntegrationProvisioned`; stubs/tests commit →
    /// `StubsCommitted`. Each half is skipped if its event is already in the log.
    fn provision(&mut self, run: &mut Run) -> R<(Vec<Command>, Vec<Line>)> {
        let design = self.approved_design(run)?;
        let mut lines = Vec::new();
        let mut cmds = Vec::new();
        let (branch, worktree) = match run.provisioned() {
            Some(x) => x,
            None => {
                let b = provision_branch(&self.root, run.id, "HEAD").map_err(provision_err)?;
                let worktree = b.worktree.display().to_string();
                cmds.extend(self.emit1(
                    run,
                    EventPayload::IntegrationProvisioned {
                        branch: b.branch.clone(),
                        worktree: worktree.clone(),
                        base_commit: b.base_commit.clone(),
                    },
                )?);
                lines.push(Line::new(
                    json!({"type":"integration_provisioned","branch":b.branch,"worktree":worktree,"base_commit":b.base_commit}),
                    format!("integration branch {} at {} (worktree {worktree})", b.branch, short(&b.base_commit)),
                ));
                (b.branch, worktree)
            }
        };
        if !run.has(|p| matches!(p, EventPayload::StubsCommitted { .. })) {
            let c = commit_scaffold(&self.root, Path::new(&worktree), &design)
                .map_err(provision_err)?;
            cmds.extend(self.emit1(
                run,
                EventPayload::StubsCommitted {
                    commit: c.commit.clone(),
                    files: c.files.clone(),
                },
            )?);
            lines.push(Line::new(
                json!({"type":"stubs_committed","branch":branch,"commit":c.commit,"files":c.files}),
                format!(
                    "committed {} scaffold file(s) on {branch} ({})",
                    c.files.len(),
                    short(&c.commit)
                ),
            ));
        }
        Ok((cmds, lines))
    }

    fn approved_design(&self, run: &Run) -> R<Design> {
        let hash = run
            .valid_design_artifact()
            .ok_or_else(|| Report::error(EX_UNEXPECTED, "NO_DESIGN", "run has no valid design"))?;
        self.get_json(&hash)
    }

    /// Every task card the log has created, by id (children of splits included).
    fn task_cards(&self, run: &Run) -> std::collections::BTreeMap<String, TaskCard> {
        let mut out = std::collections::BTreeMap::new();
        for e in &run.events {
            let EventPayload::TaskCreated {
                card,
                card_artifact,
                ..
            } = &e.payload
            else {
                continue;
            };
            let found = card
                .as_deref()
                .cloned()
                .or_else(|| self.get_json::<TaskCard>(card_artifact.as_ref()?).ok());
            if let (Some(id), Some(c)) = (&e.task_id, found) {
                out.insert(id.clone(), c);
            }
        }
        out
    }

    /// The plan as it stands: the accepted plan's header and groups, with the tasks the run has now
    /// (superseded ones left out, children of splits in their parent's group).
    fn current_plan(
        &self,
        run: &Run,
        cards: &std::collections::BTreeMap<String, TaskCard>,
    ) -> R<Plan> {
        let hash = run
            .plan_artifact()
            .ok_or_else(|| Report::error(EX_UNEXPECTED, "NO_PLAN", "run has no accepted plan"))?;
        let accepted: Plan = self.get_json(&hash)?;
        let mut live: Vec<&nox_core::state::TaskState> = run
            .state
            .tasks
            .values()
            .filter(|t| t.status != TaskStatus::Superseded)
            .collect();
        live.sort_by_key(|t| t.seq);
        let tasks: Vec<TaskCard> = live
            .iter()
            .filter_map(|t| cards.get(&t.id).cloned())
            .collect();
        let groups = accepted
            .groups
            .iter()
            .map(|g| {
                let mut g = g.clone();
                g.task_ids = live
                    .iter()
                    .filter(|t| t.group_id == g.id)
                    .map(|t| t.id.clone())
                    .collect();
                g
            })
            .collect();
        Ok(Plan {
            plan_version: accepted.plan_version,
            design_version: accepted.design_version,
            tasks,
            groups,
        })
    }

    fn lint_config(&self) -> LintConfig {
        LintConfig {
            max_dependency_depth: self.config.limits.max_dependency_depth,
            max_tasks: self.config.limits.max_tasks,
            min_effective_ctx: None,
            allowed_programs: Vec::new,
        }
    }

    fn sync_run_row(&mut self, run: &Run) -> R<()> {
        let row = RunRow {
            run_id: run.id,
            goal: run.goal(),
            status: enum_str(&run.state.run.status),
            created_at: run.events.first().map(|e| e.ts.clone()).unwrap_or_default(),
            design_artifact: run.valid_design_artifact(),
            plan_artifact: run.plan_artifact(),
            integration_branch: run.provisioned().map(|(b, _)| b),
            config_hash: run.config_hash(),
        };
        self.store.upsert_run(&row).map_err(store_err)
    }
}

fn provision_err(e: ProvisionError) -> Report {
    let code = match e {
        ProvisionError::ScaffoldConflict(_) | ProvisionError::NotGitRepo => EX_VALIDATION,
        _ => EX_UNEXPECTED,
    };
    let mut r = Report::error(code, e.code(), e.to_string());
    if let ProvisionError::ScaffoldConflict(paths) = &e {
        r.lines[0].json["paths"] = json!(paths);
        r.lines.push(Line::new(
            json!({"type":"hint","message":"resolve the conflicting paths, then run `nox approve` again"}),
            "NOX never overwrites existing files: resolve the conflicting paths, then run `nox approve` again",
        ));
    }
    r
}

struct Run {
    id: i64,
    state: State,
    events: Vec<Event>,
}

impl Run {
    fn has(&self, f: impl Fn(&EventPayload) -> bool) -> bool {
        self.events.iter().any(|e| f(&e.payload))
    }

    fn goal(&self) -> String {
        self.events
            .iter()
            .find_map(|e| match &e.payload {
                EventPayload::RunCreated { goal, .. } => Some(goal.clone()),
                _ => None,
            })
            .unwrap_or_default()
    }

    fn config_hash(&self) -> String {
        self.events
            .iter()
            .find_map(|e| match &e.payload {
                EventPayload::RunCreated { config_hash, .. } => Some(config_hash.clone()),
                _ => None,
            })
            .unwrap_or_default()
    }

    fn rejection_notes(&self) -> Vec<String> {
        self.events
            .iter()
            .filter_map(|e| match &e.payload {
                EventPayload::DesignRejected { note: Some(n), .. } if !n.trim().is_empty() => {
                    Some(n.clone())
                }
                _ => None,
            })
            .collect()
    }

    /// Parsed artifact of the latest valid `DesignReceived`.
    fn valid_design_artifact(&self) -> Option<String> {
        self.events.iter().rev().find_map(|e| match &e.payload {
            EventPayload::DesignReceived {
                parsed_artifact: Some(h),
                lint_errors,
                ..
            } if lint_errors.is_empty() => Some(h.clone()),
            _ => None,
        })
    }

    fn approved_design_version(&self) -> u32 {
        self.state.run.design_requests.max(1)
    }

    fn plan_artifact(&self) -> Option<String> {
        self.events.iter().rev().find_map(|e| match &e.payload {
            EventPayload::PlanAccepted {
                plan_artifact: Some(h),
                ..
            } => Some(h.clone()),
            _ => None,
        })
    }

    /// `(branch, worktree)` from `IntegrationProvisioned`.
    fn provisioned(&self) -> Option<(String, String)> {
        self.events.iter().find_map(|e| match &e.payload {
            EventPayload::IntegrationProvisioned {
                branch, worktree, ..
            } => Some((branch.clone(), worktree.clone())),
            _ => None,
        })
    }

    /// The open request: latest request of the kind matching the run status.
    fn open_request(&self) -> Option<(String, PlannerKind)> {
        let kind = match self.state.run.status {
            RunStatus::Designing => PlannerKind::Design,
            RunStatus::Decomposing => PlannerKind::Decompose,
            _ => return None,
        };
        self.events
            .iter()
            .rev()
            .find_map(|e| match (&e.payload, kind) {
                (EventPayload::DesignRequested { request_id, .. }, PlannerKind::Design)
                | (
                    EventPayload::PlanRequested {
                        request_id,
                        planner_kind: PlannerKind::Decompose,
                        ..
                    },
                    PlannerKind::Decompose,
                ) => Some((request_id.clone(), kind)),
                _ => None,
            })
    }

    fn invalid_replies(&self, request_id: &str) -> u32 {
        self.events
            .iter()
            .filter(|e| match &e.payload {
                EventPayload::DesignReceived {
                    request_id: r,
                    lint_errors,
                    ..
                }
                | EventPayload::PlanReceived {
                    request_id: r,
                    lint_errors,
                    ..
                } => r == request_id && !lint_errors.is_empty(),
                _ => false,
            })
            .count() as u32
    }

    fn last_request_answered(&self) -> Option<String> {
        self.events.iter().rev().find_map(|e| match &e.payload {
            EventPayload::DesignReceived {
                request_id,
                lint_errors,
                ..
            }
            | EventPayload::PlanReceived {
                request_id,
                lint_errors,
                ..
            } if lint_errors.is_empty() => Some(request_id.clone()),
            _ => None,
        })
    }

    fn last_seq_of(&self, f: impl Fn(&EventPayload) -> bool) -> Option<u64> {
        self.events
            .iter()
            .rev()
            .find(|e| f(&e.payload))
            .map(|e| e.seq)
    }

    /// Commands a crash may have left unexecuted, derived from state + log.
    fn pending_commands(&self) -> Vec<Command> {
        let s = &self.state;
        match s.run.status {
            RunStatus::Designing => {
                let trigger = self.last_seq_of(|p| {
                    matches!(
                        p,
                        EventPayload::RunCreated { .. } | EventPayload::DesignRejected { .. }
                    )
                });
                let requested =
                    self.last_seq_of(|p| matches!(p, EventPayload::DesignRequested { .. }));
                if requested < trigger {
                    vec![Command::CallPlanner {
                        request_id: nox_core::step::next_request_id(s, PlannerKind::Design),
                        kind: PlannerKind::Design,
                        prompt_artifact: None,
                    }]
                } else {
                    vec![]
                }
            }
            RunStatus::Provisioning => vec![Command::ProvisionIntegration {
                run_id: self.id,
                base_ref: String::new(),
            }],
            RunStatus::Decomposing if s.run.plan_requests == 0 => vec![Command::CallPlanner {
                request_id: nox_core::step::next_request_id(s, PlannerKind::Decompose),
                kind: PlannerKind::Decompose,
                prompt_artifact: None,
            }],
            _ => vec![],
        }
    }
}

fn prompt_line(run_id: i64, request_id: &str, kind: PlannerKind, path: &Path) -> Line {
    Line::new(
        json!({"type":"prompt_written","run_id":run_id,"request_id":request_id,"kind":kind,"path":path.display().to_string(),"instruction":planner::MANUAL_PASTE_INSTRUCTION}),
        format!(
            "{} prompt written: {}\n{}",
            enum_str(&kind),
            path.display(),
            planner::MANUAL_PASTE_INSTRUCTION
        ),
    )
}

fn enum_str<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

fn short(commit: &str) -> &str {
    &commit[..commit.len().min(12)]
}

fn project_state(root: &Path, goal: &str) -> ProjectState {
    let files = nox_exec::git::ls_files(root).unwrap_or_default();
    let readme = ["README.md", "README", "README.txt", "README.rst"]
        .iter()
        .find_map(|n| std::fs::read_to_string(root.join(n)).ok());
    ProjectState::from_files(goal, &files, readme.as_deref())
}

fn config_hash(root: &Path) -> String {
    let text = std::fs::read(root.join("nox.toml")).unwrap_or_default();
    blake3::hash(&text).to_hex().to_string()
}

fn lint_json(errors: &[LintMsg]) -> Vec<Value> {
    errors
        .iter()
        .map(|e| json!({"code":e.code,"path":e.path,"message":e.message}))
        .collect()
}

fn error_lines(errors: &[LintMsg]) -> Vec<Line> {
    errors
        .iter()
        .map(|e| {
            Line::new(
                json!({"type":"lint_error","code":e.code,"path":e.path,"message":e.message}),
                format!(
                    "  {} {}{}",
                    e.code,
                    if e.path.is_empty() {
                        String::new()
                    } else {
                        format!("{} ", e.path)
                    },
                    e.message
                ),
            )
        })
        .collect()
}

fn warning_lines(warnings: &[LintMsg]) -> Vec<Line> {
    warnings
        .iter()
        .map(|e| {
            Line::new(
                json!({"type":"lint_warning","code":e.code,"path":e.path,"message":e.message}),
                format!("  warning {} {}", e.code, e.message),
            )
        })
        .collect()
}

/// Complete anything a crash left unexecuted. Returns what was done.
fn resume(p: &mut Project, run: &mut Run) -> R<Vec<Line>> {
    let pending = run.pending_commands();
    if pending.is_empty() {
        return Ok(vec![]);
    }
    let mut lines = p.drive(run, pending)?;
    p.sync_run_row(run)?;
    if !lines.is_empty() {
        lines.insert(
            0,
            Line::new(
                json!({"type":"resumed","run_id":run.id}),
                format!("resumed run R{} after an interruption", run.id),
            ),
        );
    }
    Ok(lines)
}

fn finish(code: i32, r: R<Vec<Line>>) -> Report {
    match r {
        Ok(lines) => Report::new(code, lines),
        Err(e) => e,
    }
}

// ---------------------------------------------------------------- entry points

/// `nox plan "<goal>"`: create a run, write the design prompt file. Exit 5 (waiting for the reply).
pub fn plan_start(root: &Path, goal: &str) -> Report {
    let goal = goal.trim();
    if goal.is_empty() {
        return Report::error(EX_USAGE, "USAGE", "goal must not be empty");
    }
    finish(
        EX_WAITING,
        (|| {
            let mut p = Project::open(root)?;
            let run_id = p.store.max_run_id().map_err(store_err)? + 1;
            let mut run = Run {
                id: run_id,
                state: State::new(run_id),
                events: vec![],
            };
            let cmds = p.emit1(
                &mut run,
                EventPayload::RunCreated {
                    goal: goal.into(),
                    config_hash: config_hash(root),
                },
            )?;
            let mut lines = vec![Line::new(
                json!({"type":"run_created","run_id":run_id,"goal":goal}),
                format!("run R{run_id} created"),
            )];
            lines.extend(p.drive(&mut run, cmds)?);
            p.sync_run_row(&run)?;
            Ok(lines)
        })(),
    )
}

/// `nox plan --reply <file>`: validate the planner reply for the open request.
/// Design: valid → awaiting approval (exit 5). Plan: valid → accepted (exit 0).
/// Invalid → repair prompt (exit 3); more than `planner.max_repair_rounds` → run paused, needs human (exit 4).
pub fn plan_reply(root: &Path, reply_file: &Path) -> Report {
    let reply = match std::fs::read_to_string(reply_file) {
        Ok(t) => t,
        Err(e) => {
            return Report::error(
                EX_USAGE,
                "REPLY_UNREADABLE",
                format!("cannot read {}: {e}", reply_file.display()),
            )
        }
    };
    let r = (|| -> R<Report> {
        let mut p = Project::open(root)?;
        let mut run = p.latest_run()?;
        let mut lines = resume(&mut p, &mut run)?;
        if run.state.run.status == RunStatus::Paused {
            return Err(Report::error(
                EX_UNRESOLVED,
                "NEEDS_HUMAN",
                format!(
                    "run R{} is paused (needs human); start a new run with `nox plan \"<goal>\"`",
                    run.id
                ),
            ));
        }
        // the run waits for a replan (ladder R6): an earlier, answered decompose request is not
        // the open one, whatever the run status says
        if run.state.run.replan_open.is_some() {
            return replan_reply(&mut p, &mut run, &reply, lines);
        }
        // a task of a running plan waits for a split (ladder R4): the reply names it by child id
        if run.open_request().is_none()
            && run.state.tasks.values().any(|t| t.split_request.is_some())
        {
            return split_reply(&mut p, &mut run, &reply, lines);
        }
        let Some((request_id, kind)) = run.open_request() else {
            let answered = run
                .last_request_answered()
                .map(|r| format!("request {r} was already answered; "))
                .unwrap_or_default();
            return Err(Report::error(
                EX_USAGE,
                "ALREADY_ANSWERED",
                format!(
                    "{answered}run R{} has no open planner request (status {})",
                    run.id,
                    enum_str(&run.state.run.status)
                ),
            ));
        };
        let raw = p.put_artifact(reply.as_bytes(), "planner_reply")?;
        let (parsed, json_for_repair) = match kind {
            PlannerKind::Design => {
                match planner::parse_design_reply(&reply, p.allowed_programs()) {
                    Parsed::Valid {
                        value, warnings, ..
                    } => (Ok((Either::Design(Box::new(value)), warnings)), None),
                    Parsed::Invalid { json, errors } => (Err(errors), json),
                }
            }
            _ => {
                let design = p.approved_design(&run)?;
                match planner::parse_plan_reply(
                    &reply,
                    &design,
                    &p.lint_config(),
                    p.allowed_programs(),
                ) {
                    Parsed::Valid {
                        value, warnings, ..
                    } => (Ok((Either::Plan(value), warnings)), None),
                    Parsed::Invalid { json, errors } => (Err(errors), json),
                }
            }
        };
        match parsed {
            Err(errors) => {
                let payload = |lint: Vec<Value>| match kind {
                    PlannerKind::Design => EventPayload::DesignReceived {
                        request_id: request_id.clone(),
                        raw_artifact: Some(raw.clone()),
                        parsed_artifact: None,
                        lint_errors: lint,
                    },
                    _ => EventPayload::PlanReceived {
                        request_id: request_id.clone(),
                        raw_artifact: Some(raw.clone()),
                        parsed_artifact: None,
                        lint_errors: lint,
                    },
                };
                p.emit1(&mut run, payload(lint_json(&errors)))?;
                let round = run.invalid_replies(&request_id);
                let max = p.config.planner.max_repair_rounds;
                if round > max {
                    p.emit1(
                        &mut run,
                        EventPayload::RunPaused {
                            reason: Some(format!(
                                "needs_human: {request_id} still invalid after {max} repair round(s)"
                            )),
                        },
                    )?;
                    p.sync_run_row(&run)?;
                    lines.push(Line::new(
                        json!({"type":"needs_human","run_id":run.id,"request_id":request_id,"errors":lint_json(&errors)}),
                        format!("reply for {request_id} is still invalid after {max} repair round(s); run R{} paused (needs human). Errors:", run.id),
                    ));
                    lines.extend(error_lines(&errors));
                    return Ok(Report::new(EX_UNRESOLVED, lines));
                }
                let text =
                    planner::repair_prompt(&request_id, json_for_repair.as_ref(), &errors, round);
                let path = planner::repair_path(&p.root, &request_id, round);
                atomic_write(&path, text.as_bytes()).map_err(io_err)?;
                p.sync_run_row(&run)?;
                lines.push(Line::new(
                    json!({"type":"reply_invalid","run_id":run.id,"request_id":request_id,"round":round,"max_rounds":max,"errors":lint_json(&errors)}),
                    format!("reply for {request_id} is invalid (repair round {round} of {max}):"),
                ));
                lines.extend(error_lines(&errors));
                lines.push(Line::new(
                    json!({"type":"prompt_written","run_id":run.id,"request_id":request_id,"kind":"repair","path":path.display().to_string(),"instruction":planner::MANUAL_PASTE_INSTRUCTION}),
                    format!("repair prompt written: {}\n{}", path.display(), planner::MANUAL_PASTE_INSTRUCTION),
                ));
                Ok(Report::new(EX_VALIDATION, lines))
            }
            Ok((Either::Design(design), warnings)) => {
                let bytes = serde_json::to_vec_pretty(&design).expect("design serializes");
                let parsed = p.put_artifact(&bytes, "design")?;
                let cmds = p.emit1(
                    &mut run,
                    EventPayload::DesignReceived {
                        request_id: request_id.clone(),
                        raw_artifact: Some(raw),
                        parsed_artifact: Some(parsed),
                        lint_errors: vec![],
                    },
                )?;
                lines.push(Line::new(
                    json!({"type":"design_valid","run_id":run.id,"request_id":request_id}),
                    format!("design reply for {request_id} is valid"),
                ));
                lines.extend(warning_lines(&warnings));
                lines.extend(p.drive(&mut run, cmds)?);
                p.sync_run_row(&run)?;
                let code = if run.state.run.status == RunStatus::Running {
                    EX_OK
                } else {
                    EX_WAITING
                };
                Ok(Report::new(code, lines))
            }
            Ok((Either::Plan(plan), warnings)) => {
                let plan_bytes = serde_json::to_vec_pretty(&plan).expect("plan serializes");
                let plan_hash = p.put_artifact(&plan_bytes, "plan")?;
                let mut cards = Vec::new();
                for t in &plan.tasks {
                    let b = serde_json::to_vec_pretty(t).expect("card serializes");
                    cards.push(p.put_artifact(&b, "task_card")?);
                }
                let mut batch = vec![(
                    None,
                    EventPayload::PlanReceived {
                        request_id: request_id.clone(),
                        raw_artifact: Some(raw),
                        parsed_artifact: Some(plan_hash.clone()),
                        lint_errors: vec![],
                    },
                )];
                for (t, card) in plan.tasks.iter().zip(&cards) {
                    let group_id = plan
                        .groups
                        .iter()
                        .find(|g| g.task_ids.contains(&t.id))
                        .map(|g| g.id.clone());
                    batch.push((
                        Some(t.id.clone()),
                        EventPayload::TaskCreated {
                            card_artifact: Some(card.clone()),
                            parent: None,
                            card: Some(Box::new(t.clone())),
                            group_id,
                        },
                    ));
                }
                batch.push((
                    None,
                    EventPayload::PlanAccepted {
                        plan_artifact: Some(plan_hash.clone()),
                        task_count: plan.tasks.len() as u32,
                        group_count: plan.groups.len() as u32,
                    },
                ));
                p.emit(&mut run, batch)?;
                let accepted_seq = run.events.last().map(|e| e.seq).unwrap_or(0);
                p.store
                    .record_plan(run.id, &plan, &cards, accepted_seq)
                    .map_err(store_err)?;
                p.sync_run_row(&run)?;
                lines.push(Line::new(
                    json!({"type":"plan_accepted","run_id":run.id,"plan_artifact":plan_hash,"tasks":plan.tasks.len(),"groups":plan.groups.len()}),
                    format!(
                        "plan accepted: {} task(s) in {} group(s). Preview with `nox plan --dry-run`",
                        plan.tasks.len(),
                        plan.groups.len()
                    ),
                ));
                lines.extend(warning_lines(&warnings));
                for (code, path, message) in
                    crate::subagents::resolve(&p.root, &p.config).lint(&plan.tasks)
                {
                    lines.push(Line::new(
                        json!({"type":"lint_warning","code":code,"path":path,"message":message}),
                        format!("  warning {code} {message}"),
                    ));
                }
                Ok(Report::new(EX_OK, lines))
            }
        }
    })();
    r.unwrap_or_else(|e| e)
}

enum Either {
    Design(Box<Design>),
    Plan(Plan),
}

/// Answer to the open replan request (ladder R6): the new tasks take the place of everything not
/// finished. The run must be quiet (nothing in flight), which it is once `nox run` has stopped.
fn replan_reply(p: &mut Project, run: &mut Run, reply: &str, mut lines: Vec<Line>) -> R<Report> {
    use std::collections::BTreeSet;
    let request_id = run.state.run.replan_open.clone().unwrap_or_default();
    if run.state.tasks.values().any(|t| t.is_active()) {
        return Err(Report::error(
            EX_USAGE,
            "REPLAN_NOT_QUIET",
            "attempts are still in flight: let `nox run` finish or `nox resume` it, then answer the replan",
        ));
    }
    let raw = p.put_artifact(reply.as_bytes(), "planner_reply")?;
    let design = p.approved_design(run)?;
    let cards = p.task_cards(run);
    let plan = p.current_plan(run, &cards)?;
    let frozen: BTreeSet<String> = run
        .state
        .tasks
        .values()
        .filter(|t| t.status == TaskStatus::Done)
        .map(|t| t.id.clone())
        .collect();
    let existing: BTreeSet<String> = run.state.tasks.keys().cloned().collect();
    let parsed = planner::parse_replan_reply(
        reply,
        &plan,
        &frozen,
        &existing,
        &design,
        &p.lint_config(),
        p.allowed_programs(),
    );
    match parsed {
        Parsed::Invalid { json, errors } => {
            p.emit1(
                run,
                EventPayload::PlanReceived {
                    request_id: request_id.clone(),
                    raw_artifact: Some(raw),
                    parsed_artifact: None,
                    lint_errors: lint_json(&errors),
                },
            )?;
            let round = run.invalid_replies(&request_id);
            let max = p.config.planner.max_repair_rounds;
            if round > max {
                // the run stays `decomposing`: `nox retry` / `nox abandon` on the task that asked
                // cancels the replan
                p.sync_run_row(run)?;
                lines.push(Line::new(
                    json!({"type":"needs_human","run_id":run.id,"request_id":request_id,"errors":lint_json(&errors)}),
                    format!("reply for {request_id} is still invalid after {max} repair round(s); `nox retry <task>` or `nox abandon <task>` on the task that asked cancels the replan. Errors:"),
                ));
                lines.extend(error_lines(&errors));
                return Ok(Report::new(EX_UNRESOLVED, lines));
            }
            let text = planner::repair_prompt(&request_id, json.as_ref(), &errors, round);
            let path = planner::repair_path(&p.root, &request_id, round);
            atomic_write(&path, text.as_bytes()).map_err(io_err)?;
            p.sync_run_row(run)?;
            lines.push(Line::new(
                json!({"type":"reply_invalid","run_id":run.id,"request_id":request_id,"round":round,"max_rounds":max,"errors":lint_json(&errors)}),
                format!("reply for {request_id} is invalid (repair round {round} of {max}):"),
            ));
            lines.extend(error_lines(&errors));
            lines.push(Line::new(
                json!({"type":"prompt_written","run_id":run.id,"request_id":request_id,"kind":"repair","path":path.display().to_string(),"instruction":planner::MANUAL_PASTE_INSTRUCTION}),
                format!("repair prompt written: {}\n{}", path.display(), planner::MANUAL_PASTE_INSTRUCTION),
            ));
            Ok(Report::new(EX_VALIDATION, lines))
        }
        Parsed::Valid {
            value: reply_tasks,
            json,
            warnings,
        } => {
            let patch = p.put_artifact(
                &serde_json::to_vec_pretty(&json).expect("json serializes"),
                "replan_patch",
            )?;
            let new_ids: Vec<String> = reply_tasks.tasks.iter().map(|t| t.id.clone()).collect();
            // what the reducer supersedes: unfinished, not frozen, not new (the run is quiet)
            let superseded: Vec<String> = run
                .state
                .tasks
                .values()
                .filter(|t| !t.status.is_terminal() && !frozen.contains(&t.id))
                .map(|t| t.id.clone())
                .collect();
            let mut batch = vec![(
                None,
                EventPayload::PlanReceived {
                    request_id: request_id.clone(),
                    raw_artifact: Some(raw),
                    parsed_artifact: Some(patch),
                    lint_errors: vec![],
                },
            )];
            let mut hashes = Vec::new();
            for c in &reply_tasks.tasks {
                let bytes = serde_json::to_vec_pretty(c).expect("card serializes");
                let h = p.put_artifact(&bytes, "task_card")?;
                batch.push((
                    Some(c.id.clone()),
                    EventPayload::TaskCreated {
                        card_artifact: Some(h.clone()),
                        parent: None,
                        card: Some(Box::new(c.clone())),
                        group_id: nox_core::replan::group_of(&reply_tasks, &c.id).map(String::from),
                    },
                ));
                hashes.push(h);
            }
            batch.push((
                None,
                EventPayload::ReplanApplied {
                    failure_report_artifact: None,
                    frozen_task_ids: frozen.iter().cloned().collect(),
                    new_task_ids: new_ids.clone(),
                },
            ));
            p.emit(run, batch)?;
            let seq = run.events.last().map(|e| e.seq).unwrap_or(0);
            p.store
                .record_replan(
                    run.id,
                    &superseded,
                    &reply_tasks.tasks,
                    &hashes,
                    &|id| nox_core::replan::group_of(&reply_tasks, id).map(String::from),
                    seq,
                )
                .map_err(store_err)?;
            p.sync_run_row(run)?;
            lines.push(Line::new(
                json!({"type":"replan_accepted","run_id":run.id,"superseded":superseded,"new":new_ids}),
                format!(
                    "replan applied: {} replaced by {}. Continue with `nox resume`",
                    if superseded.is_empty() { "nothing".to_string() } else { superseded.join(", ") },
                    new_ids.join(", ")
                ),
            ));
            lines.extend(warning_lines(&warnings));
            Ok(Report::new(EX_OK, lines))
        }
    }
}

/// Answer to an open split request (ladder R4). The reply names its task by the children's ids
/// (`T3.1` → `T3`); a reply that names none is judged against the only open request.
fn split_reply(p: &mut Project, run: &mut Run, reply: &str, mut lines: Vec<Line>) -> R<Report> {
    use nox_core::split::{self, SplitLimits};
    let open: Vec<(String, String)> = run
        .state
        .tasks
        .values()
        .filter_map(|t| t.split_request.clone().map(|r| (t.id.clone(), r)))
        .collect();
    let named = planner::extract_json(reply)
        .ok()
        .and_then(|j| j["children"][0]["id"].as_str().map(str::to_string))
        .and_then(|id| split::parent_of(&id).map(str::to_string));
    let target = match (&named, open.as_slice()) {
        (Some(t), _) if open.iter().any(|(id, _)| id == t) => {
            open.iter().find(|(id, _)| id == t).cloned()
        }
        (_, [only]) => Some(only.clone()),
        _ => None,
    };
    let Some((task_id, request_id)) = target else {
        let waiting: Vec<&str> = open.iter().map(|(t, _)| t.as_str()).collect();
        return Err(Report::error(
            EX_USAGE,
            "SPLIT_REPLY_UNMATCHED",
            format!(
                "the reply names no task that waits for a split (waiting: {}); child ids look like `T3.1`",
                waiting.join(", ")
            ),
        ));
    };
    let raw = p.put_artifact(reply.as_bytes(), "planner_reply")?;
    let design = p.approved_design(run)?;
    let cards = p.task_cards(run);
    let parent = cards.get(&task_id).cloned().ok_or_else(|| {
        Report::error(
            EX_UNEXPECTED,
            "NO_CARD",
            format!("no task card for {task_id}"),
        )
    })?;
    let plan = p.current_plan(run, &cards)?;
    let limits = SplitLimits {
        max_depth: p.config.limits.max_split_depth,
        ..Default::default()
    };
    let parsed = planner::parse_split_reply(
        reply,
        &parent,
        &plan,
        &design,
        &p.lint_config(),
        p.allowed_programs(),
        &limits,
    );
    match parsed {
        Parsed::Invalid { json, errors } => {
            p.emit1(
                run,
                EventPayload::PlanReceived {
                    request_id: request_id.clone(),
                    raw_artifact: Some(raw),
                    parsed_artifact: None,
                    lint_errors: lint_json(&errors),
                },
            )?;
            let round = run.invalid_replies(&request_id);
            let max = p.config.planner.max_repair_rounds;
            if round > max {
                // the task stays parked: `nox retry` / `nox abandon` decide, the run is not paused
                p.sync_run_row(run)?;
                lines.push(Line::new(
                    json!({"type":"needs_human","run_id":run.id,"request_id":request_id,"task_id":task_id,"errors":lint_json(&errors)}),
                    format!("reply for {request_id} is still invalid after {max} repair round(s); {task_id} stays with a human (`nox retry {task_id}` or `nox abandon {task_id}`). Errors:"),
                ));
                lines.extend(error_lines(&errors));
                return Ok(Report::new(EX_UNRESOLVED, lines));
            }
            let text = planner::repair_prompt(&request_id, json.as_ref(), &errors, round);
            let path = planner::repair_path(&p.root, &request_id, round);
            atomic_write(&path, text.as_bytes()).map_err(io_err)?;
            p.sync_run_row(run)?;
            lines.push(Line::new(
                json!({"type":"reply_invalid","run_id":run.id,"request_id":request_id,"round":round,"max_rounds":max,"errors":lint_json(&errors)}),
                format!("reply for {request_id} is invalid (repair round {round} of {max}):"),
            ));
            lines.extend(error_lines(&errors));
            lines.push(Line::new(
                json!({"type":"prompt_written","run_id":run.id,"request_id":request_id,"kind":"repair","path":path.display().to_string(),"instruction":planner::MANUAL_PASTE_INSTRUCTION}),
                format!("repair prompt written: {}\n{}", path.display(), planner::MANUAL_PASTE_INSTRUCTION),
            ));
            Ok(Report::new(EX_VALIDATION, lines))
        }
        Parsed::Valid {
            value: children,
            json,
            warnings,
        } => {
            let patch = p.put_artifact(
                &serde_json::to_vec_pretty(&json).expect("json serializes"),
                "split_patch",
            )?;
            let group = run
                .state
                .tasks
                .get(&task_id)
                .map(|t| t.group_id.clone())
                .filter(|g| !g.is_empty());
            let mut batch = vec![(
                None,
                EventPayload::PlanReceived {
                    request_id: request_id.clone(),
                    raw_artifact: Some(raw),
                    parsed_artifact: Some(patch.clone()),
                    lint_errors: vec![],
                },
            )];
            let mut hashes = Vec::new();
            for c in &children {
                let bytes = serde_json::to_vec_pretty(c).expect("card serializes");
                let h = p.put_artifact(&bytes, "task_card")?;
                batch.push((
                    Some(c.id.clone()),
                    EventPayload::TaskCreated {
                        card_artifact: Some(h.clone()),
                        parent: Some(task_id.clone()),
                        card: Some(Box::new(c.clone())),
                        group_id: group.clone(),
                    },
                ));
                hashes.push(h);
            }
            let ids: Vec<String> = children.iter().map(|c| c.id.clone()).collect();
            batch.push((
                Some(task_id.clone()),
                EventPayload::TaskSplit {
                    children: ids.clone(),
                    plan_patch_artifact: Some(patch),
                },
            ));
            p.emit(run, batch)?;
            let seq = run.events.last().map(|e| e.seq).unwrap_or(0);
            p.store
                .record_split(run.id, &task_id, &children, &hashes, seq)
                .map_err(store_err)?;
            p.sync_run_row(run)?;
            lines.push(Line::new(
                json!({"type":"split_accepted","run_id":run.id,"task_id":task_id,"children":ids}),
                format!(
                    "{task_id} split into {}; what waited for it now waits for all of them. Continue with `nox resume`",
                    ids.join(", ")
                ),
            ));
            lines.extend(warning_lines(&warnings));
            Ok(Report::new(EX_OK, lines))
        }
    }
}

/// Approval screen for the design awaiting approval (NOX spec Phase 3 req4).
pub fn approval_screen(root: &Path) -> Report {
    let r = (|| -> R<Report> {
        let mut p = Project::open(root)?;
        let mut run = p.latest_run()?;
        let resumed = resume(&mut p, &mut run)?;
        if !resumed.is_empty() {
            return Ok(Report::new(EX_WAITING, resumed));
        }
        if run.state.run.status != RunStatus::AwaitingDesignApproval {
            return Err(Report::error(
                EX_USAGE,
                "NOTHING_TO_APPROVE",
                format!(
                    "run R{} has no design awaiting approval (status {})",
                    run.id,
                    enum_str(&run.state.run.status)
                ),
            ));
        }
        let d = p.approved_design(&run)?;
        Ok(Report::new(EX_OK, design_summary(run.id, &d)))
    })();
    r.unwrap_or_else(|e| e)
}

fn design_summary(run_id: i64, d: &Design) -> Vec<Line> {
    let mut h = format!(
        "Design for run R{run_id} (version {})\n\n",
        d.design_version
    );
    h.push_str(&format!("Summary: {}\n\nComponents:\n", d.summary));
    for c in &d.components {
        h.push_str(&format!(
            "  {} — {} [{}]\n",
            c.id,
            c.responsibility,
            c.paths.join(", ")
        ));
    }
    h.push_str("\nContracts:\n");
    for c in &d.contracts {
        h.push_str(&format!(
            "  {} {} {} ({}): {}\n",
            c.id,
            enum_str(&c.kind),
            c.name,
            c.file,
            c.signature
        ));
    }
    let cv = &d.conventions;
    h.push_str(&format!(
        "\nConventions:\n  naming: {}\n  errors: {}\n  dates: {}\n  logging: {}\n  imports: {}\n",
        cv.naming, cv.errors, cv.dates, cv.logging, cv.imports
    ));
    for o in &cv.other {
        h.push_str(&format!("  {o}\n"));
    }
    h.push_str("\nAcceptance:\n");
    for a in &d.acceptance {
        h.push_str(&format!("  {}: {}\n", a.id, a.argv.join(" ")));
    }
    h.push_str(&format!(
        "\nScaffold: {} stub file(s), {} test file(s)",
        d.stubs.len(),
        d.test_files.len()
    ));
    vec![Line::new(
        json!({
            "type":"design_summary","run_id":run_id,"design_version":d.design_version,"summary":d.summary,
            "components":d.components.iter().map(|c| json!({"id":c.id,"responsibility":c.responsibility,"paths":c.paths})).collect::<Vec<_>>(),
            "contracts":d.contracts.iter().map(|c| json!({"id":c.id,"kind":c.kind,"name":c.name,"file":c.file,"signature":c.signature})).collect::<Vec<_>>(),
            "conventions":d.conventions,
            "acceptance":d.acceptance.iter().map(|a| json!({"id":a.id,"argv":a.argv})).collect::<Vec<_>>(),
            "stub_files":d.stubs.len(),"test_files":d.test_files.len()
        }),
        h,
    )]
}

/// `nox approve`: approve the design → provision the integration branch, commit stubs/tests, write the
/// decompose prompt (exit 5). Re-running after an interruption or a scaffold conflict continues where it stopped.
pub fn approve(root: &Path, note: Option<&str>) -> Report {
    finish(
        EX_WAITING,
        (|| {
            let mut p = Project::open(root)?;
            let mut run = p.latest_run()?;
            let resumed = resume(&mut p, &mut run)?;
            if !resumed.is_empty() {
                return Ok(resumed);
            }
            if run.state.run.status != RunStatus::AwaitingDesignApproval {
                return Err(Report::error(
                    EX_USAGE,
                    "NOTHING_TO_APPROVE",
                    format!(
                        "run R{} has no design awaiting approval (status {})",
                        run.id,
                        enum_str(&run.state.run.status)
                    ),
                ));
            }
            let v = run.approved_design_version();
            let cmds = p.emit1(
                &mut run,
                EventPayload::DesignApproved {
                    design_version: v,
                    note: note.map(str::to_string),
                },
            )?;
            let mut lines = vec![Line::new(
                json!({"type":"design_approved","run_id":run.id,"design_version":v}),
                format!("design approved (run R{})", run.id),
            )];
            lines.extend(p.drive(&mut run, cmds)?);
            p.sync_run_row(&run)?;
            Ok(lines)
        })(),
    )
}

/// `nox reject --note`: back to design; the note is appended to the next design prompt (exit 5).
pub fn reject(root: &Path, note: &str) -> Report {
    finish(
        EX_WAITING,
        (|| {
            let mut p = Project::open(root)?;
            let mut run = p.latest_run()?;
            resume(&mut p, &mut run)?;
            if run.state.run.status != RunStatus::AwaitingDesignApproval {
                return Err(Report::error(
                    EX_USAGE,
                    "NOTHING_TO_REJECT",
                    format!(
                        "run R{} has no design awaiting approval (status {})",
                        run.id,
                        enum_str(&run.state.run.status)
                    ),
                ));
            }
            let v = run.approved_design_version();
            let cmds = p.emit1(
                &mut run,
                EventPayload::DesignRejected {
                    design_version: v,
                    note: Some(note.to_string()),
                },
            )?;
            let mut lines = vec![Line::new(
                json!({"type":"design_rejected","run_id":run.id,"note":note}),
                format!(
                    "design rejected (run R{}); the note goes into the next design prompt",
                    run.id
                ),
            )];
            lines.extend(p.drive(&mut run, cmds)?);
            p.sync_run_row(&run)?;
            Ok(lines)
        })(),
    )
}

/// `nox plan --dry-run`: table of the accepted plan, group summary, parallelism preview.
pub fn dry_run(root: &Path) -> Report {
    let r = (|| -> R<Report> {
        let p = Project::open_readonly(root)?;
        let run = p.latest_run()?;
        let hash = run.plan_artifact().ok_or_else(|| {
            Report::error(
                EX_USAGE,
                "NO_PLAN",
                format!(
                    "run R{} has no accepted plan yet (status {})",
                    run.id,
                    enum_str(&run.state.run.status)
                ),
            )
        })?;
        let plan: Plan = p.get_json(&hash)?;
        let start = parallel_start(&plan);
        let branch = run.provisioned().map(|(b, _)| b);
        let text = render_plan_table(run.id, &plan, &start, branch.as_deref());
        Ok(Report::new(
            EX_OK,
            vec![Line::new(
                json!({"type":"plan","run_id":run.id,"plan":plan,"parallel_start":start}),
                text,
            )],
        ))
    })();
    r.unwrap_or_else(|e| e)
}

/// Tasks that could run together at start: no dependencies, greedily chosen so that no two conflict
/// (explicit `conflicts_with`, overlapping write globs, shared lock).
pub fn parallel_start(plan: &Plan) -> Vec<String> {
    let mut chosen: Vec<&TaskCard> = Vec::new();
    for t in plan.tasks.iter().filter(|t| t.depends_on.is_empty()) {
        let clash = chosen.iter().any(|u| {
            t.conflicts_with.contains(&u.id)
                || u.conflicts_with.contains(&t.id)
                || t.locks.iter().any(|l| u.locks.contains(l))
                || t.files_write.iter().any(|a| {
                    u.files_write
                        .iter()
                        .any(|b| nox_core::globs::globs_may_overlap(a, b))
                })
        });
        if !clash {
            chosen.push(t);
        }
    }
    chosen.iter().map(|t| t.id.clone()).collect()
}

fn dash(v: &[String]) -> String {
    if v.is_empty() {
        "-".into()
    } else {
        v.join(",")
    }
}

pub fn render_plan_table(
    run_id: i64,
    plan: &Plan,
    start: &[String],
    integration_branch: Option<&str>,
) -> String {
    let header = [
        "id",
        "title",
        "kind",
        "deps",
        "writes",
        "checks",
        "difficulty",
    ];
    let rows: Vec<[String; 7]> = plan
        .tasks
        .iter()
        .map(|t| {
            [
                t.id.clone(),
                t.title.clone(),
                enum_str(&t.kind),
                dash(&t.depends_on),
                dash(&t.files_write),
                dash(
                    &t.checks
                        .iter()
                        .map(|c| c.id().to_string())
                        .collect::<Vec<_>>(),
                ),
                t.difficulty.to_string(),
            ]
        })
        .collect();
    let mut widths: Vec<usize> = header.iter().map(|h| h.chars().count()).collect();
    for r in &rows {
        for (w, c) in widths.iter_mut().zip(r.iter()) {
            *w = (*w).max(c.chars().count());
        }
    }
    let fmt_row = |cells: Vec<&str>| -> String {
        cells
            .iter()
            .zip(&widths)
            .map(|(c, w)| format!("{c:<w$}"))
            .collect::<Vec<_>>()
            .join(" | ")
            .trim_end()
            .to_string()
    };
    let mut s = format!(
        "Plan for run R{run_id}: plan v{}, design v{}, {} task(s), {} group(s)\n",
        plan.plan_version,
        plan.design_version,
        plan.tasks.len(),
        plan.groups.len()
    );
    if let Some(b) = integration_branch {
        s.push_str(&format!("Integration branch: {b}\n"));
    }
    s.push('\n');
    s.push_str(&fmt_row(header.to_vec()));
    s.push('\n');
    s.push_str(
        &widths
            .iter()
            .map(|w| "-".repeat(*w))
            .collect::<Vec<_>>()
            .join("-|-"),
    );
    s.push('\n');
    for r in &rows {
        s.push_str(&fmt_row(r.iter().map(String::as_str).collect()));
        s.push('\n');
    }
    s.push_str("\nGroups:\n");
    for g in &plan.groups {
        s.push_str(&format!(
            "  {} {}: {} ({} integration check(s))\n",
            g.id,
            g.name,
            g.task_ids.join(", "),
            g.integration_checks.len()
        ));
    }
    s.push_str(&format!(
        "\nTasks that could run together at start: {}",
        if start.is_empty() {
            "none".into()
        } else {
            start.join(", ")
        }
    ));
    s
}

/// Latest run id and status for `nox status` (read-only).
pub fn run_status(root: &Path) -> Option<(i64, String, String)> {
    let db = root.join(".nox").join("nox.db");
    let store = Store::open_readonly(&db).ok()?;
    let id = store.max_run_id().ok()?;
    if id == 0 {
        return None;
    }
    let events = store.events_since(id, 0, None).ok()?;
    let mut state = State::new(id);
    for e in &events {
        state = step(&state, e).0;
    }
    let goal = events
        .iter()
        .find_map(|e| match &e.payload {
            EventPayload::RunCreated { goal, .. } => Some(goal.clone()),
            _ => None,
        })
        .unwrap_or_default();
    Some((id, enum_str(&state.run.status), goal))
}
