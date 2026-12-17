//! Parallel run loop (spec 8.1–8.4, 8.6): the main thread owns the event store and the reducer.
//! After every applied batch it calls `schedule::tick_with`, turns each `DispatchTask` into one
//! atomic batch `GrantIssued` (+`LockAcquired`) + `TaskDispatched`, and starts one worker thread per
//! attempt. Workers and the serial merge consumer only send event batches back over a channel;
//! batches of attempts that are no longer in flight are dropped (stale results never apply).

use crate::backends::{self, BackendSpec};
use crate::exit::*;
use crate::merge::{self, MergeCtx, MergeJob, MergeMsg};
use crate::planning::{Line, Report, FAULT_ENV};
use crate::prompt;
use crate::worker::{self, AttemptJob, CheckEnv, Msg, Semaphore};
use nox_core::schedule::{self, SchedMemo};
use nox_core::state::CoreConfig;
use nox_core::{step, State};
use nox_exec::attempt;
use nox_protocol::*;
use nox_store::{atomic_write, ArtifactStore, Config, Store, StoreError};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// `nox pause` talks to a live `nox run` through this file: `pause` or `pause-hard`.
pub const CONTROL_FILE: &str = ".nox/control";

static INTERRUPTED: AtomicBool = AtomicBool::new(false);

extern "C" fn on_sigint(_: libc::c_int) {
    INTERRUPTED.store(true, Ordering::SeqCst);
    // a second Ctrl-C terminates immediately
    unsafe {
        libc::signal(libc::SIGINT, libc::SIG_DFL);
    }
}

/// Ctrl-C during `nox run`: cancel running attempts (not counted), pause the run, exit 130.
pub fn install_interrupt_handler() {
    unsafe {
        libc::signal(libc::SIGINT, on_sigint as *const () as libc::sighandler_t);
    }
}

/// How long NOX waits for RAM (idle run, or a check set) before giving up.
const RAM_WAIT_S: u64 = 60;

/// `[verification] shared_env` with `{root}` replaced by the project root: worktrees live in
/// different directories, so a shared cache path has to be absolute.
fn expand_root(
    env: &std::collections::BTreeMap<String, String>,
    root: &Path,
) -> std::collections::BTreeMap<String, String> {
    let root = nox_protocol::spawn::plain_path(root).display().to_string();
    env.iter()
        .map(|(k, v)| (k.clone(), v.replace("{root}", &root)))
        .collect()
}

#[derive(Clone, Debug, Default)]
pub struct RunOpts {
    /// overrides `parallel.max_parallel_agents` for this invocation
    pub max_parallel: Option<u32>,
    /// overrides `[subagents] provider` for this invocation
    pub subagents: Option<String>,
}

/// The reducer's view of `nox.toml` (+ backend slots as endpoint slots).
pub fn core_config(cfg: &Config, backends: &[BackendSpec]) -> CoreConfig {
    let serialize =
        cfg.parallel.read_write_overlap == nox_store::config::ReadWriteOverlap::Serialize;
    CoreConfig {
        max_attempts_per_task: cfg.limits.max_attempts_per_task,
        max_attempts_run: cfg.limits.max_attempts_run,
        max_split_depth: cfg.limits.max_split_depth,
        max_replans_per_run: cfg.limits.max_replans_per_run,
        max_parallel_agents: cfg.parallel.max_parallel_agents.max(1),
        max_parallel_checks: cfg.parallel.max_parallel_checks.max(1),
        min_free_ram_mb: cfg.parallel.min_free_ram_mb,
        stall_timeout_s: cfg.limits.stall_timeout_s,
        conflict_requeue_limit: cfg.parallel.conflict_requeue_limit,
        checkpoint_every_merges: cfg.parallel.checkpoint_every_merges,
        max_dependency_depth: cfg.limits.max_dependency_depth,
        large_diff_lines: cfg.limits.large_diff_lines,
        max_tasks: cfg.limits.max_tasks,
        allowed_programs: cfg.verification.allowed_programs.clone(),
        read_write_overlap_allow_frozen: !serialize,
        cascade_abandon: cfg.limits.cascade_abandon,
        read_write_overlap_serialize: serialize,
        reroute_after_ticks: cfg.parallel.reroute_after_ticks,
        starvation_ticks: cfg.parallel.starvation_ticks,
        endpoint_slots: backends.iter().map(|b| (b.id.clone(), b.slots)).collect(),
        endpoints: backends
            .iter()
            .map(|b| (b.id.clone(), b.resources.clone()))
            .collect(),
        circuit_open_s: cfg.parallel.circuit_open_s,
        ..CoreConfig::default()
    }
}

/// A run folded from the log.
pub struct Loaded {
    pub run_id: i64,
    pub state: State,
    pub events: Vec<Event>,
    pub cards: BTreeMap<String, TaskCard>,
    pub integration: Option<(String, PathBuf)>,
    pub goal: String,
    /// design acceptance checks (final acceptance)
    pub acceptance: Vec<Acceptance>,
    /// the design's contracts (O3 signature checks, in-flight rule)
    pub contracts: Vec<Contract>,
    /// the design's conventions (shown to the planner when a task is split)
    pub conventions: Option<serde_json::Value>,
    pub groups: Vec<TaskGroup>,
    /// the last event that moved the integration head was `IntegrationReset`
    pub reset_last: bool,
}

/// Paths of the design's stubs (the frozen interfaces of `read_write_overlap = "allow_frozen"`),
/// from the last valid `DesignReceived`. Every fold of the log needs them: the reducer checks the
/// conflict rule too.
fn stub_paths(events: &[Event], artifacts: Option<&ArtifactStore>) -> Vec<String> {
    let design = events.iter().rev().find_map(|e| match &e.payload {
        EventPayload::DesignReceived {
            parsed_artifact: Some(h),
            lint_errors,
            ..
        } if lint_errors.is_empty() => {
            serde_json::from_slice::<serde_json::Value>(&artifacts?.get(h).ok()?).ok()
        }
        _ => None,
    });
    design
        .and_then(|v| v["stubs"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|s| s["path"].as_str().map(String::from))
        .collect()
}

pub fn load(
    store: &Store,
    artifacts: Option<&ArtifactStore>,
    run_id: i64,
    core: CoreConfig,
) -> Result<Loaded, StoreError> {
    let events = store.events_since(run_id, 0, None)?;
    let mut state = State::new(run_id);
    state.config = core;
    state.config.frozen = stub_paths(&events, artifacts);
    // the log lowers it after an OOM (FailureClassified), so it starts at the configured cap
    state.run.dynamic_cap = state.config.max_parallel_agents;
    let mut cards = BTreeMap::new();
    let mut integration = None;
    let mut goal = String::new();
    let mut acceptance = Vec::new();
    let mut contracts = Vec::new();
    let mut conventions = None;
    let mut groups = Vec::new();
    // what each planner request asked for: a reply is read according to it
    let mut request_kinds: BTreeMap<String, PlannerKind> = BTreeMap::new();
    let mut reset_last = false;
    let json_of = |h: &Option<String>| -> Option<serde_json::Value> {
        let bytes = artifacts?.get(h.as_ref()?).ok()?;
        serde_json::from_slice(&bytes).ok()
    };
    for e in &events {
        state = step(&state, e).0;
        match &e.payload {
            EventPayload::DesignReceived {
                parsed_artifact,
                lint_errors,
                ..
            } if lint_errors.is_empty() => {
                if let Some(v) = json_of(parsed_artifact) {
                    acceptance =
                        serde_json::from_value(v["acceptance"].clone()).unwrap_or_default();
                    contracts = serde_json::from_value(v["contracts"].clone()).unwrap_or_default();
                    conventions = Some(v["conventions"].clone()).filter(|c| !c.is_null());
                }
            }
            EventPayload::PlanRequested {
                request_id,
                planner_kind,
                ..
            } => {
                request_kinds.insert(request_id.clone(), *planner_kind);
            }
            EventPayload::PlanReceived {
                request_id,
                parsed_artifact,
                lint_errors,
                ..
            } if lint_errors.is_empty() => {
                // a plan sets the groups, a replan adds to them, a split answer has none (and
                // must not wipe them)
                let found = json_of(parsed_artifact).and_then(|v| {
                    serde_json::from_value::<Vec<TaskGroup>>(v["groups"].clone()).ok()
                });
                match (request_kinds.get(request_id), found) {
                    (Some(PlannerKind::Replan), Some(g)) => {
                        nox_core::replan::add_groups(&mut groups, &g)
                    }
                    (Some(PlannerKind::Split), _) | (_, None) => {}
                    (_, Some(g)) => groups = g,
                }
            }
            // what a replan superseded is no longer waited for by its group
            EventPayload::ReplanApplied { .. } => {
                for g in &mut groups {
                    g.task_ids.retain(|t| {
                        state
                            .tasks
                            .get(t)
                            .is_none_or(|t| t.status != TaskStatus::Superseded)
                    });
                }
            }
            // a group is complete when all its tasks are done: the children replace the parent
            EventPayload::TaskSplit { children, .. } => {
                if let Some(parent) = &e.task_id {
                    nox_core::split::swap_in_groups(&mut groups, parent, children);
                }
            }
            EventPayload::MergeSucceeded { .. } => reset_last = false,
            EventPayload::IntegrationReset { .. } => reset_last = true,
            EventPayload::TaskCreated {
                card,
                card_artifact,
                ..
            } => {
                let c = card.as_deref().cloned().or_else(|| {
                    let a = artifacts?;
                    let bytes = a.get(card_artifact.as_ref()?).ok()?;
                    serde_json::from_slice::<TaskCard>(&bytes).ok()
                });
                if let Some(c) = c {
                    cards.insert(c.id.clone(), c);
                }
            }
            EventPayload::IntegrationProvisioned {
                branch, worktree, ..
            } => integration = Some((branch.clone(), PathBuf::from(worktree))),
            EventPayload::RunCreated { goal: g, .. } => goal = g.clone(),
            _ => {}
        }
    }
    Ok(Loaded {
        run_id,
        state,
        events,
        cards,
        integration,
        goal,
        acceptance,
        contracts,
        conventions,
        groups,
        reset_last,
    })
}

struct Worker {
    cancel: Arc<AtomicBool>,
    handle: JoinHandle<()>,
}

struct Engine<'o> {
    root: PathBuf,
    store: Store,
    artifacts: ArtifactStore,
    cfg: Config,
    backends: Vec<BackendSpec>,
    subagents: crate::subagents::Resolved,
    run_id: i64,
    state: State,
    cards: BTreeMap<String, TaskCard>,
    memo: SchedMemo,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    merge_tx: Option<Sender<MergeMsg>>,
    merge_thread: Option<JoinHandle<()>>,
    workers: BTreeMap<(String, u32), Worker>,
    deferred_discards: Vec<(String, u32, bool)>,
    merging: BTreeSet<String>,
    check_env: CheckEnv,
    out: &'o mut dyn FnMut(&Line),
    fatal: Option<(i32, String)>,
    git_errors: u32,
    stub_hits: BTreeMap<(String, u32), Vec<String>>,
    interrupted: bool,
    acceptance: Vec<Acceptance>,
    contracts: Vec<Contract>,
    conventions: Option<serde_json::Value>,
    groups: Vec<TaskGroup>,
    ckpt_pending: bool,
    ckpt_n: u32,
    final_wanted: bool,
    /// stopped for a human although no single task is to blame (exit 4)
    human_stop: Option<String>,
    last_sample: Instant,
    ram_wait_since: Option<Instant>,
    /// since when every ready task waits on a held endpoint (circuit, backoff, bucket)
    capacity_wait_since: Option<Instant>,
}

type Batch = Vec<(Option<String>, Option<u32>, EventPayload)>;

impl Engine<'_> {
    fn line(&mut self, json: serde_json::Value, human: impl Into<String>) {
        (self.out)(&Line::new(json, human));
    }

    fn emit(&mut self, batch: Batch) -> Vec<Command> {
        if batch.is_empty() {
            return vec![];
        }
        let ts = nox_store::now_rfc3339_ms();
        let new: Vec<NewEvent> = batch
            .iter()
            .map(|(task_id, attempt, payload)| NewEvent {
                run_id: self.run_id,
                ts: ts.clone(),
                task_id: task_id.clone(),
                attempt: *attempt,
                candidate: attempt.map(|_| 1),
                payload: payload.clone(),
            })
            .collect();
        let seqs = match self.store.append(new).and_then(|s| {
            self.store.flush()?;
            Ok(s)
        }) {
            Ok(s) => s,
            Err(e) => {
                self.fatal = Some((EX_UNEXPECTED, format!("event store: {e}")));
                return vec![];
            }
        };
        let mut cmds = Vec::new();
        for ((task_id, attempt, payload), seq) in batch.into_iter().zip(seqs) {
            let kind = payload.kind_str();
            let event = Event {
                seq,
                v: EVENT_VERSION,
                run_id: self.run_id,
                ts: ts.clone(),
                task_id,
                attempt,
                candidate: attempt.map(|_| 1),
                payload,
            };
            let (s, c) = step(&self.state, &event);
            self.state = s;
            self.project(&event);
            self.report_event(&event);
            cmds.extend(c);
            if std::env::var(FAULT_ENV).ok().as_deref() == Some(kind) {
                std::process::exit(137);
            }
        }
        cmds
    }

    fn emit_task(&mut self, task: &str, attempt: Option<u32>, events: Vec<EventPayload>) {
        let batch = events
            .into_iter()
            .map(|p| (Some(task.to_string()), attempt, p))
            .collect();
        let cmds = self.emit(batch);
        self.handle(cmds);
    }

    /// Keep the projection tables in step with the log (best effort: they are rebuildable).
    fn project(&mut self, e: &Event) {
        let run = self.run_id;
        match &e.payload {
            EventPayload::CheckpointPassed {
                merged_task_ids, ..
            } => {
                let _ = self.store.mark_checkpoint(run, merged_task_ids);
            }
            EventPayload::IntegrationReset { to_commit, .. } => {
                let _ = self.store.drop_merges_from(run, to_commit);
            }
            _ => {}
        }
        let Some(task) = e.task_id.clone() else {
            return;
        };
        let attempt = e.attempt.unwrap_or(0);
        let ts = e.ts.clone();
        let row = |f: &dyn Fn(&mut nox_store::AttemptRow)| {
            let mut r = nox_store::AttemptRow {
                task_id: task.clone(),
                attempt,
                ..Default::default()
            };
            f(&mut r);
            r
        };
        let st = &mut self.store;
        let _ = match &e.payload {
            EventPayload::TaskDispatched { base_commit, .. } => {
                let t = &self.state.tasks[&task];
                let a = t.in_flight.as_ref().map(|a| a.attempt).unwrap_or(0);
                let r = nox_store::AttemptRow {
                    task_id: task.clone(),
                    attempt: a,
                    model_id: t.model_id.clone(),
                    level: Some(t.level),
                    status: Some("running".into()),
                    base_commit: Some(base_commit.clone()),
                    branch: t.in_flight.as_ref().map(|a| a.branch.clone()),
                    started_at: Some(ts.clone()),
                    ..Default::default()
                };
                st.upsert_attempt(run, &r)
            }
            EventPayload::AttemptStarted { prompt_hash, .. } => st.upsert_attempt(
                run,
                &row(&|r| r.prompt_artifact = Some(prompt_hash.clone())),
            ),
            EventPayload::AttemptFinished { status, .. } => {
                st.upsert_attempt(run, &row(&|r| r.status = Some(enum_str(status))))
            }
            EventPayload::FailureClassified {
                class, signature, ..
            } => st.upsert_attempt(
                run,
                &row(&|r| {
                    r.status = Some("failed".into());
                    r.failure_class = Some(nox_core::classify::class_name(*class).into());
                    r.error_sig = Some(signature.clone());
                    r.finished_at = Some(ts.clone());
                }),
            ),
            EventPayload::CheckFinished {
                check_id,
                phase,
                status,
                duration_ms,
                output_artifact,
                ..
            } => st.record_check(
                run,
                &task,
                attempt,
                check_id,
                &enum_str(phase),
                &enum_str(status),
                *duration_ms,
                output_artifact.as_deref(),
            ),
            EventPayload::MergeQueued { .. } => {
                match self.state.merge_queue.iter().find(|m| m.task_id == task) {
                    Some(m) => st.set_merge_queue(
                        run,
                        &task,
                        Some((
                            m.attempt,
                            &m.branch,
                            &m.base_commit,
                            "queued",
                            m.enqueued_seq,
                        )),
                    ),
                    None => Ok(()),
                }
            }
            EventPayload::MergeFailed { .. } => st.set_merge_queue(run, &task, None),
            EventPayload::MergeSucceeded { new_head, old_head } => {
                let branch = self
                    .state
                    .merged
                    .last()
                    .map(|m| m.branch.clone())
                    .unwrap_or_default();
                let _ = st.set_merge_queue(run, &task, None);
                let _ = st.upsert_attempt(
                    run,
                    &row(&|r| {
                        r.status = Some("merged".into());
                        r.finished_at = Some(ts.clone());
                    }),
                );
                st.record_merge(run, &task, old_head, new_head, &branch)
                    .map(|_| ())
            }
            EventPayload::EdgeAdded {
                task_id,
                other_id,
                edge_kind,
                ..
            } => st.add_task_edge(run, task_id, other_id, edge_kind),
            _ => Ok(()),
        };
        if let Some(t) = self.state.tasks.get(&task) {
            let r = nox_store::TaskStatusRow {
                task_id: t.id.clone(),
                kind: backends::kind_str(t.kind),
                status: enum_str(&t.status),
                group_id: t.group_id.clone(),
                level: t.level,
                model_id: t.model_id.clone(),
                rung: t.rung,
                attempts_counted: t.attempts_counted,
                updated_seq: e.seq,
            };
            let _ = self.store.upsert_task_status(run, &r);
        }
    }

    /// A classified failure becomes either a discovered dependency (red checks called into the
    /// stub of an unfinished task: `EdgeAdded`, not counted) or a ladder step appended to the same
    /// batch, so no tick can dispatch between the failure and its consequence.
    fn shape_failure(
        &self,
        task_id: &str,
        mut events: Vec<EventPayload>,
        stub: Option<Vec<String>>,
    ) -> Vec<EventPayload> {
        let Some(i) = events
            .iter()
            .position(|e| matches!(e, EventPayload::FailureClassified { .. }))
        else {
            return events;
        };
        let Some(t) = self.state.tasks.get(task_id) else {
            return events;
        };
        let owners = stub
            .map(|paths| self.stub_owners(task_id, &paths))
            .unwrap_or_default();
        if !owners.is_empty() {
            events.remove(i);
            for o in owners {
                events.push(EventPayload::EdgeAdded {
                    task_id: task_id.to_string(),
                    other_id: o,
                    edge_kind: "depends_on".into(),
                    reason: "stub_not_implemented".into(),
                });
            }
            return events;
        }
        if let EventPayload::FailureClassified {
            class, signature, ..
        } = &events[i]
        {
            if let Some((from, to, change)) =
                nox_core::ladder::for_task(t, *class, signature, &self.state)
            {
                events.insert(
                    i + 1,
                    EventPayload::LadderAdvanced {
                        from_rung: from,
                        to_rung: to,
                        change,
                    },
                );
                // R4 and R6: ask the planner; the task waits for the reply
                if let EventPayload::FailureClassified {
                    evidence_excerpt, ..
                } = &events[i]
                {
                    for (k, request) in self
                        .planner_requests(task_id, to, evidence_excerpt)
                        .into_iter()
                        .enumerate()
                    {
                        events.insert(i + 2 + k, request);
                    }
                }
            }
        }
        events
    }

    /// What the ladder step to rung `to` asks of the planner: a split (R4) or a replan (R6), as
    /// the events that park the task; nothing for the other rungs.
    fn planner_requests(&self, task_id: &str, to: u8, failure: &str) -> Vec<EventPayload> {
        match to {
            4 => vec![self.split_request(task_id, failure)],
            6 => {
                let frozen: Vec<String> = self
                    .state
                    .tasks
                    .values()
                    .filter(|t| t.status == TaskStatus::Done)
                    .map(|t| t.id.clone())
                    .collect();
                vec![
                    EventPayload::ReplanRequested {
                        failure_report_artifact: None,
                        frozen_task_ids: frozen,
                    },
                    EventPayload::PlanRequested {
                        request_id: nox_core::step::next_replan_request_id(&self.state),
                        prompt_artifact: None,
                        planner_kind: PlannerKind::Replan,
                        prompt_version: Some(nox_intel::planner::REPLAN_TEMPLATE_VERSION.into()),
                    },
                ]
            }
            _ => vec![],
        }
    }

    /// The prompt of the open replan request, written once the run is quiet (so it shows the
    /// final state) to `.nox/prompts/<request_id>.md`; returns its path.
    fn write_replan_prompt(&self) -> Option<std::path::PathBuf> {
        let request_id = self.state.run.replan_open.clone()?;
        let trigger = self
            .state
            .tasks
            .values()
            .find(|t| t.replan_request.as_deref() == Some(request_id.as_str()))?;
        let tail = |s: &str| -> String {
            let n = s.chars().count();
            s.chars().skip(n.saturating_sub(600)).collect()
        };
        let stuck: Vec<serde_json::Value> = self
            .state
            .tasks
            .values()
            .filter(|t| matches!(t.status, TaskStatus::NeedsHuman | TaskStatus::Blocked))
            .map(|t| {
                json!({
                    "task_id": t.id,
                    "status": t.status,
                    "last_failure": t.last_failure.as_ref().map(|(c, e)| json!({"class": c, "evidence": tail(e)})),
                })
            })
            .collect();
        let report = json!({
            "request_id": request_id,
            "trigger": trigger.id,
            "stuck_tasks": stuck,
            "replans_used": self.state.run.replans_used,
            "max_replans_per_run": self.state.config.max_replans_per_run,
        });
        let finished: Vec<serde_json::Value> = self
            .state
            .tasks
            .values()
            .filter(|t| t.status == TaskStatus::Done)
            .filter_map(|t| self.cards.get(&t.id))
            .map(|c| json!({"id": c.id, "title": c.title, "files_write": c.files_write, "contracts": c.contracts}))
            .collect();
        let replace: Vec<TaskCard> = self
            .state
            .tasks
            .values()
            .filter(|t| !t.status.is_terminal())
            .filter_map(|t| self.cards.get(&t.id).cloned())
            .collect();
        let first_id =
            nox_core::replan::next_id_number(self.state.tasks.keys().map(String::as_str));
        let text = nox_intel::planner::render_replan_prompt(
            &report,
            &json!(finished),
            &replace,
            self.conventions.as_ref(),
            &self.contracts,
            first_id,
            self.state.config.max_tasks,
            &self.state.config.allowed_programs,
        );
        let path = nox_intel::planner::prompt_path(&self.root, &request_id);
        atomic_write(&path, text.as_bytes()).ok()?;
        Some(path)
    }

    /// The `PlanRequested{split}` event for `task_id`, with its prompt written to
    /// `.nox/prompts/<request_id>.md` for the manual planner (`nox plan --reply` answers it).
    fn split_request(&self, task_id: &str, failure: &str) -> EventPayload {
        let request_id = nox_core::step::next_split_request_id(&self.state, task_id);
        let mut artifact = None;
        if let Some(card) = self.cards.get(task_id) {
            let contracts: Vec<Contract> = self
                .contracts
                .iter()
                .filter(|c| card.contracts.contains(&c.id))
                .cloned()
                .collect();
            let limits = nox_core::split::SplitLimits {
                max_depth: self.state.config.max_split_depth,
                ..Default::default()
            };
            let text = nox_intel::planner::render_split_prompt(
                card,
                failure,
                self.conventions.as_ref(),
                &contracts,
                &limits,
                &self.state.config.allowed_programs,
            );
            let _ = atomic_write(
                nox_intel::planner::prompt_path(&self.root, &request_id),
                text.as_bytes(),
            );
            artifact = self.artifacts.put(text.as_bytes(), "prompt").ok();
        }
        EventPayload::PlanRequested {
            request_id,
            prompt_artifact: artifact,
            planner_kind: PlannerKind::Split,
            prompt_version: Some(nox_intel::planner::SPLIT_TEMPLATE_VERSION.into()),
        }
    }

    /// Unfinished tasks (other than `task_id`, and not depending on it) that own one of `paths`.
    fn stub_owners(&self, task_id: &str, paths: &[String]) -> Vec<String> {
        let mut out: Vec<String> = self
            .state
            .tasks
            .values()
            .filter(|o| o.id != task_id && !o.status.is_terminal())
            .filter(|o| {
                paths.iter().any(|p| {
                    o.files_write
                        .iter()
                        .any(|g| nox_core::globs::glob_match(g, p))
                })
            })
            .filter(|o| !depends_transitively(&self.state, &o.id, task_id))
            .map(|o| o.id.clone())
            .collect();
        out.sort();
        out
    }

    /// Spec 8.6 CONFLICT_POLICY: a task bounced `conflict_requeue_limit` times by content conflicts
    /// gets a hard `conflicts_with` edge to the merged tasks it collided with (never concurrent
    /// again); conflicting past the limit once more with that edge → `needs_human` (reducer).
    fn conflict_policy(&mut self, task_id: &str, attempt: u32, events: &[EventPayload]) {
        let partners: Vec<String> = events
            .iter()
            .filter_map(|e| match e {
                EventPayload::ConflictDetected { with_task_ids, .. } => Some(with_task_ids.clone()),
                _ => None,
            })
            .flatten()
            .filter(|p| p != task_id)
            .collect();
        let Some(t) = self.state.tasks.get(task_id) else {
            return;
        };
        let limit = self.state.config.conflict_requeue_limit.max(1);
        if partners.is_empty() || t.hard_edges > 0 || t.conflict_requeues < limit {
            return;
        }
        let edges = partners
            .into_iter()
            .map(|p| EventPayload::EdgeAdded {
                task_id: task_id.to_string(),
                other_id: p,
                edge_kind: "conflicts_with".into(),
                reason: "merge_conflict_limit".into(),
            })
            .collect();
        self.emit_task(task_id, Some(attempt), edges);
    }

    /// One human/JSON line for the events worth showing live.
    fn report_event(&mut self, e: &Event) {
        let task = e.task_id.clone().unwrap_or_default();
        let a = e.attempt.unwrap_or(0);
        match &e.payload {
            EventPayload::TaskDispatched { executor_id, .. } => self.line(
                json!({"type":"dispatched","task_id":task,"backend":executor_id}),
                format!("▶ {task} dispatched on {executor_id}"),
            ),
            EventPayload::AttemptFinished {
                status: AdapterRunStatus::Produced,
                ..
            } => self.line(
                json!({"type":"verifying","task_id":task,"attempt":a}),
                format!("… {task} attempt {a}: verifying"),
            ),
            EventPayload::FailureClassified {
                class,
                evidence_excerpt,
                ..
            } => {
                let status = self
                    .state
                    .tasks
                    .get(&task)
                    .map(|t| t.status)
                    .unwrap_or(TaskStatus::Pending);
                let first = evidence_excerpt.lines().next().unwrap_or("").to_string();
                self.line(
                    json!({"type":"attempt_failed","task_id":task,"attempt":a,"class":class,"status":status,"evidence":first}),
                    format!(
                        "✖ {task} attempt {a}: {} → {} {first}",
                        nox_core::classify::class_name(*class),
                        enum_str(&status)
                    ),
                );
            }
            EventPayload::MergeSucceeded { new_head, .. } => self.line(
                json!({"type":"merged","task_id":task,"attempt":a,"head":new_head}),
                format!("✔ {task} merged → {}", short(new_head)),
            ),
            EventPayload::LadderAdvanced {
                from_rung,
                to_rung,
                change,
            } => self.line(
                json!({"type":"ladder","task_id":task,"from":from_rung,"to":to_rung,"change":change}),
                format!(
                    "  {task}: ladder R{from_rung} → R{to_rung}{}",
                    change
                        .get("note")
                        .and_then(|n| n.as_str())
                        .map(|n| format!(" ({n})"))
                        .unwrap_or_default()
                ),
            ),
            EventPayload::PlanRequested {
                request_id,
                planner_kind: PlannerKind::Replan,
                ..
            } => self.line(
                json!({"type":"replan_asked","task_id":task,"request_id":request_id}),
                format!("  {task} needs a replan: nothing new is dispatched until it is answered"),
            ),
            EventPayload::PlanRequested {
                request_id,
                planner_kind: PlannerKind::Split,
                ..
            } => {
                let path = nox_intel::planner::prompt_path(&self.root, request_id);
                self.line(
                    json!({"type":"split_requested","task_id":task,"request_id":request_id,"prompt":path.display().to_string()}),
                    format!(
                        "  {task} needs a split: paste {} into your AI chat, then `nox plan --reply <file>` and `nox resume`",
                        path.display()
                    ),
                );
            }
            EventPayload::EdgeAdded {
                other_id, reason, ..
            } if reason == "stub_not_implemented" => self.line(
                json!({"type":"dependency_discovered","task_id":task,"depends_on":other_id}),
                format!("  {task} calls the unfinished stub of {other_id}: waits for it (not counted)"),
            ),
            EventPayload::MergeFailed { reason, .. } => self.line(
                json!({"type":"merge_failed","task_id":task,"attempt":a,"reason":reason}),
                format!(
                    "↻ {task} merge failed ({}); it will run again",
                    enum_str(reason)
                ),
            ),
            EventPayload::IntegrationDiverged { expected, actual } => self.line(
                json!({"type":"integration_diverged","expected":expected,"actual":actual}),
                format!(
                    "integration branch moved outside NOX (expected {}, found {}); needs human",
                    short(expected),
                    short(actual)
                ),
            ),
            _ => {}
        }
    }

    /// Execute reducer commands.
    fn handle(&mut self, cmds: Vec<Command>) {
        let mut queue: std::collections::VecDeque<Command> = cmds.into();
        while let Some(cmd) = queue.pop_front() {
            match cmd {
                Command::CreateWorktree {
                    task_id,
                    attempt,
                    base_commit,
                    ..
                } => self.spawn_attempt(&task_id, attempt, &base_commit),
                Command::EnqueueMerge {
                    task_id, attempt, ..
                } => {
                    let pos = self.state.merge_queue.len() as u32;
                    let batch = vec![(
                        Some(task_id.clone()),
                        Some(attempt),
                        EventPayload::MergeQueued {
                            queue_position: pos,
                        },
                    )];
                    queue.extend(self.emit(batch));
                    self.send_merge(&task_id);
                }
                Command::DiscardWorktree {
                    task_id,
                    attempt,
                    delete_branch,
                    ..
                } => {
                    if self.workers.contains_key(&(task_id.clone(), attempt)) {
                        self.deferred_discards
                            .push((task_id, attempt, delete_branch));
                    } else {
                        self.discard(&task_id, attempt, delete_branch);
                    }
                }
                Command::RunChecks { task_id, .. } if task_id == "__final__" => {
                    queue.extend(self.finalize());
                }
                Command::Notify { level, message } => {
                    if message.starts_with("InvariantViolation") {
                        let batch = vec![(
                            None,
                            None,
                            EventPayload::RunPaused {
                                reason: Some(message.clone()),
                            },
                        )];
                        queue.extend(self.emit(batch));
                        self.fatal = Some((EX_UNEXPECTED, message.clone()));
                    }
                    self.line(
                        json!({"type":"notify","level":level,"message":message}),
                        format!("{level}: {message}"),
                    );
                }
                _ => {}
            }
        }
    }

    fn discard(&mut self, task_id: &str, attempt: u32, delete_branch: bool) {
        let path = attempt::attempt_worktree(&self.root, task_id, attempt);
        let branch = attempt::attempt_branch(self.run_id, task_id, attempt);
        attempt::discard_worktree(&self.root, &path, delete_branch.then_some(branch.as_str()));
    }

    /// All tasks merged → final acceptance on the merge consumer; `RunFinished` when it is green.
    fn finalize(&mut self) -> Vec<Command> {
        if self.ckpt_pending {
            self.final_wanted = true;
        } else {
            self.request_checkpoint(true);
        }
        vec![]
    }

    /// Checks a checkpoint at the current head runs, each with the merge index that owns it.
    fn checkpoint_checks(&self, final_: bool) -> Vec<(Check, Option<usize>)> {
        // owner of a check: how many merges since the last green checkpoint come before it (0 = a
        // task merged before that checkpoint); see `checkpoint.rs`
        let idx = |task: &str| {
            self.state
                .merged
                .iter()
                .position(|m| m.task_id == task)
                .map_or(0, |p| p + 1)
        };
        let done = |t: &str| {
            self.state
                .tasks
                .get(t)
                .map(|t| t.status == TaskStatus::Done)
                .unwrap_or(false)
        };
        let mut out: Vec<(Check, Option<usize>)> = Vec::new();
        for t in self
            .state
            .tasks
            .values()
            .filter(|t| t.status == TaskStatus::Done)
        {
            if let Some(c) = self.cards.get(&t.id) {
                for ch in &c.checks {
                    out.push((ch.clone(), Some(idx(&t.id))));
                }
            }
        }
        for g in &self.groups {
            if !g.task_ids.is_empty() && g.task_ids.iter().all(|t| done(t)) {
                let owner = g.task_ids.iter().map(|t| idx(t)).max().unwrap_or(0);
                for ch in &g.integration_checks {
                    out.push((ch.clone(), Some(owner)));
                }
            }
        }
        if final_ {
            for a in &self.acceptance {
                out.push((
                    Check::Command {
                        id: a.id.clone(),
                        tier: OracleTier::O3,
                        argv: a.argv.clone(),
                        cwd: ".".into(),
                        timeout_s: a.timeout_s,
                        expect: Expect {
                            exit_code: 0,
                            stdout_regex: None,
                            stderr_regex_absent: None,
                        },
                        env: None,
                    },
                    None,
                ));
            }
        }
        let mut seen = BTreeSet::new();
        out.retain(|(c, _)| seen.insert(c.id().to_string()));
        out
    }

    fn request_checkpoint(&mut self, final_: bool) {
        self.ckpt_n += 1;
        let job = crate::checkpoint::CkptJob {
            n: self.ckpt_n,
            commit: self.state.integration_head.clone(),
            merges: self
                .state
                .merged
                .iter()
                .map(|m| crate::checkpoint::MergedStep {
                    task_id: m.task_id.clone(),
                    old_head: m.old_head.clone(),
                    new_head: m.new_head.clone(),
                })
                .collect(),
            checks: self.checkpoint_checks(final_),
            final_,
        };
        let merged = job.merges.len();
        if let Some(tx) = &self.merge_tx {
            if tx.send(MergeMsg::Checkpoint(job)).is_ok() {
                self.ckpt_pending = true;
            }
        }
        let head = self.state.integration_head.clone();
        self.line(
            json!({"type":"checkpoint_started","final":final_,"head":head,"merges":merged}),
            if final_ {
                format!("final acceptance at {}", short(&head))
            } else {
                format!("checkpoint at {} ({merged} merge(s))", short(&head))
            },
        );
    }

    /// After a merge: checkpoint every `checkpoint_every_merges` merges and when a group completes.
    fn maybe_checkpoint(&mut self, merged_task: &str) {
        if self.ckpt_pending || self.state.run.status != RunStatus::Running {
            return;
        }
        let every = self.state.config.checkpoint_every_merges;
        let due = every > 0 && self.state.merges_since_checkpoint >= every;
        let group_done = self.groups.iter().any(|g| {
            g.task_ids.iter().any(|t| t == merged_task)
                && g.task_ids.iter().all(|t| {
                    self.state
                        .tasks
                        .get(t)
                        .map(|t| t.status == TaskStatus::Done)
                        .unwrap_or(false)
                })
        });
        if due || group_done {
            self.request_checkpoint(false);
        }
    }

    fn on_checkpoint(&mut self, final_: bool, outcome: crate::checkpoint::CkptOutcome) {
        self.ckpt_pending = false;
        let batch = outcome
            .events
            .into_iter()
            .map(|e| (None, None, e))
            .collect();
        let cmds = self.emit(batch);
        self.handle(cmds);
        if outcome.passed {
            let head = self.state.integration_head.clone();
            self.line(
                json!({"type":"checkpoint_passed","final":final_,"head":head}),
                format!("checkpoint green at {}", short(&head)),
            );
            if final_ && self.state.run.status == RunStatus::Finalizing {
                let cmds = self.emit(vec![(
                    None,
                    None,
                    EventPayload::RunFinished {
                        reason: Some("all tasks merged; final acceptance green".into()),
                    },
                )]);
                self.handle(cmds);
            }
        } else if let Some(c) = outcome.culprit {
            self.integration_reset(c);
        } else {
            let why = outcome
                .unattributed
                .unwrap_or_else(|| "checkpoint failed".into());
            let reason = if final_ {
                format!("final acceptance failed: {why}")
            } else {
                format!("checkpoint failed: {why}")
            };
            self.line(
                json!({"type":"checkpoint_failed","final":final_,"reason":reason}),
                reason.clone(),
            );
            let cmds = self.emit(vec![(
                None,
                None,
                EventPayload::RunPaused {
                    reason: Some(reason.clone()),
                },
            )]);
            self.handle(cmds);
            self.human_stop = Some(reason);
        }
        if self.final_wanted && self.state.run.status == RunStatus::Finalizing {
            self.final_wanted = false;
            self.request_checkpoint(true);
        }
    }

    /// Spec 8.7: move the integration head back to before the culprit's merge. The culprit reruns
    /// (counted INTEGRATION_FAILURE); merged or running tasks that depend on it are invalidated (not
    /// counted); the other merges after it are re-queued and rebased onto the new head.
    fn integration_reset(&mut self, c: crate::checkpoint::Culprit) {
        let merged = self.state.merged.clone();
        let Some(pos) = merged.iter().position(|m| m.task_id == c.task_id) else {
            if let Some(tx) = &self.merge_tx {
                let _ = tx.send(MergeMsg::Continue);
            }
            return;
        };
        let to = merged[pos].old_head.clone();
        let dropped: Vec<String> = merged[pos..].iter().map(|m| m.task_id.clone()).collect();
        let mut invalidated = vec![c.task_id.clone()];
        for t in self.state.tasks.values() {
            if t.id != c.task_id
                && (dropped.contains(&t.id) || t.in_flight.is_some())
                && depends_transitively(&self.state, &t.id, &c.task_id)
            {
                invalidated.push(t.id.clone());
            }
        }
        let requeued: Vec<String> = dropped
            .iter()
            .filter(|t| !invalidated.contains(t))
            .cloned()
            .collect();
        let sig = format!("CHECKPOINT:{}", c.failed_check_ids.join(","));
        let evidence = worker::failure(FailureClass::IntegrationFailure, &sig, &c.evidence);
        let mut batch: Batch = vec![(
            None,
            None,
            EventPayload::IntegrationReset {
                to_commit: to.clone(),
                invalidated_task_ids: invalidated.clone(),
                requeued_task_ids: requeued.clone(),
            },
        )];
        let ladder = self.state.tasks.get(&c.task_id).and_then(|t| {
            nox_core::ladder::for_task(t, FailureClass::IntegrationFailure, &sig, &self.state)
        });
        batch.push((Some(c.task_id.clone()), None, evidence));
        if let Some((from, to_rung, change)) = ladder {
            batch.push((
                Some(c.task_id.clone()),
                None,
                EventPayload::LadderAdvanced {
                    from_rung: from,
                    to_rung,
                    change,
                },
            ));
            for request in self.planner_requests(&c.task_id, to_rung, &c.evidence) {
                batch.push((Some(c.task_id.clone()), None, request));
            }
        }
        let cmds = self.emit(batch);
        if let Some(tx) = &self.merge_tx {
            let _ = tx.send(MergeMsg::Reset(to.clone()));
        }
        self.line(
            json!({"type":"integration_reset","to":to,"culprit":c.task_id,"invalidated":invalidated,"requeued":requeued}),
            format!(
                "checkpoint red: {} broke it; integration reset to {} (re-queued: {})",
                c.task_id,
                short(&to),
                if requeued.is_empty() { "none".to_string() } else { requeued.join(", ") }
            ),
        );
        self.handle(cmds);
        // attempts that lost their task (invalidated dependents) stop now
        self.cancel_stale_workers();
        let queued: Vec<String> = self
            .state
            .merge_queue
            .iter()
            .map(|m| m.task_id.clone())
            .collect();
        for t in queued {
            self.send_merge(&t);
        }
    }

    fn send_merge(&mut self, task_id: &str) {
        let Some(item) = self
            .state
            .merge_queue
            .iter()
            .find(|m| m.task_id == task_id)
            .cloned()
        else {
            return;
        };
        if self.merging.contains(task_id)
            || matches!(
                self.state.run.status,
                RunStatus::Failed | RunStatus::Aborted
            )
        {
            return;
        }
        let checks = self
            .cards
            .get(task_id)
            .map(|c| c.checks.clone())
            .unwrap_or_default();
        let job = MergeJob {
            task_id: task_id.to_string(),
            attempt: item.attempt,
            branch: item.branch.clone(),
            worktree: attempt::attempt_worktree(&self.root, task_id, item.attempt),
            base_commit: item.base_commit.clone(),
            checks,
        };
        if let Some(tx) = &self.merge_tx {
            if tx.send(MergeMsg::Job(job)).is_ok() {
                self.merging.insert(task_id.to_string());
            }
        }
    }

    fn spawn_attempt(&mut self, task_id: &str, attempt: u32, base_commit: &str) {
        let Some(card) = self.cards.get(task_id).cloned() else {
            self.emit_task(
                task_id,
                Some(attempt),
                vec![
                    EventPayload::AttemptFinished {
                        status: AdapterRunStatus::Crashed,
                        summary: Some("task card missing".into()),
                        output_artifact: None,
                        tokens: None,
                    },
                    worker::failure(FailureClass::Env, "ENV:no_card", "task card missing"),
                ],
            );
            return;
        };
        let task = &self.state.tasks[task_id];
        let level = task.level;
        let backend = task
            .model_id
            .as_ref()
            .and_then(|m| self.backends.iter().find(|b| &b.id == m))
            .or(self.backends.first())
            .cloned()
            .expect("at least one backend");
        let mut context = task.last_failure.as_ref().map(|(class, evidence)| {
            format!(
                "## Previous attempt\n\nAttempt {} of this task failed ({class}). Fix the cause; do not repeat the same change.\n\n```\n{}\n```\n",
                attempt.saturating_sub(1),
                evidence.trim()
            )
        });
        // ladder R3: after a failure that showed missing context, every later attempt gets more
        if let (true, Some((_, evidence))) = (task.wide_context, task.last_failure.as_ref()) {
            let wide = crate::context::wide(
                &self.root,
                base_commit,
                task_id,
                &self.state,
                &self.contracts,
                evidence,
            );
            if !wide.is_empty() {
                context = Some(format!("{}\n{wide}\n", context.unwrap_or_default()));
            }
        }
        let inst = crate::subagents::install::plan(
            self.subagents.for_task(&card),
            &self.subagents.catalog,
            &backend,
            &crate::subagents::install::Options {
                skills: self.cfg.subagents.skills,
                max_skills_tokens: self.cfg.subagents.max_skills_tokens,
                extra_skills: &card.skills,
            },
        );
        let (setup_files, env) = (inst.setup_files, inst.env);
        let in_flight = nox_core::inflight::interfaces(&self.state, task_id, &self.contracts);
        let text = prompt::render_task_prompt(
            &card,
            inst.preamble.as_deref(),
            context.as_deref(),
            &in_flight,
        );
        let prompt_hash = self
            .artifacts
            .put(text.as_bytes(), "prompt")
            .unwrap_or_else(|_| blake3::hash(text.as_bytes()).to_hex().to_string());
        let _ = atomic_write(
            self.root
                .join(".nox/prompts")
                .join(format!("R{}-{}-a{attempt}.md", self.run_id, task_id)),
            text.as_bytes(),
        );
        let cancel = Arc::new(AtomicBool::new(false));
        let job = AttemptJob {
            root: self.root.clone(),
            run_id: self.run_id,
            card,
            attempt,
            base_commit: base_commit.to_string(),
            backend,
            level,
            prompt: text,
            prompt_hash,
            stall_timeout_s: self.cfg.limits.stall_timeout_s,
            checks: self.check_env.clone(),
            setup_files,
            env,
            cancel: cancel.clone(),
            tx: self.tx.clone(),
        };
        let handle = std::thread::Builder::new()
            .name(format!("nox-{task_id}-a{attempt}"))
            .spawn(move || worker::run_attempt(job))
            .expect("spawn attempt thread");
        self.workers
            .insert((task_id.to_string(), attempt), Worker { cancel, handle });
    }

    fn on_msg(&mut self, msg: Msg) {
        match msg {
            Msg::Events {
                task_id,
                attempt,
                events,
            } => {
                let live = self
                    .state
                    .tasks
                    .get(&task_id)
                    .and_then(|t| t.in_flight.as_ref())
                    .map(|a| a.attempt)
                    == Some(attempt);
                let stub = self.stub_hits.remove(&(task_id.clone(), attempt));
                if live {
                    let events = self.shape_failure(&task_id, events, stub);
                    let events = self.capacity_events(&task_id, events);
                    let conflict = events.iter().any(|e| {
                        matches!(
                            e,
                            EventPayload::MergeFailed {
                                reason: MergeFailureReason::Conflict,
                                ..
                            }
                        )
                    });
                    let copy = conflict.then(|| events.clone());
                    let merged = events
                        .iter()
                        .any(|e| matches!(e, EventPayload::MergeSucceeded { .. }));
                    self.emit_task(&task_id, Some(attempt), events);
                    if merged {
                        self.maybe_checkpoint(&task_id);
                    }
                    if let Some(evs) = copy {
                        self.conflict_policy(&task_id, attempt, &evs);
                    }
                }
            }
            Msg::Checkpoint { final_, outcome } => self.on_checkpoint(final_, outcome),
            Msg::StubHit {
                task_id,
                attempt,
                paths,
            } => {
                self.stub_hits.insert((task_id, attempt), paths);
            }
            Msg::Exited { task_id, attempt } => {
                if let Some(w) = self.workers.remove(&(task_id.clone(), attempt)) {
                    let _ = w.handle.join();
                }
                let (now, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.deferred_discards)
                    .into_iter()
                    .partition(|(t, a, _)| *t == task_id && *a == attempt);
                self.deferred_discards = later;
                for (t, a, d) in now {
                    self.discard(&t, a, d);
                }
            }
            Msg::MergeDone { task_id, git_error } => {
                self.merging.remove(&task_id);
                match git_error {
                    None => self.git_errors = 0,
                    Some(why) => {
                        self.git_errors += 1;
                        self.line(
                            json!({"type":"git_error","task_id":task_id,"message":why,"consecutive":self.git_errors}),
                            format!("git error while merging {task_id}: {why}"),
                        );
                        if self.git_errors >= 3 {
                            let msg = format!(
                                "merge queue stopped after {} consecutive git errors (last: {why})",
                                self.git_errors
                            );
                            let cmds = self.emit(vec![(
                                None,
                                None,
                                EventPayload::RunPaused {
                                    reason: Some(msg.clone()),
                                },
                            )]);
                            self.handle(cmds);
                            self.fatal = Some((EX_UNEXPECTED, msg));
                            return;
                        }
                    }
                }
                // a bounced or reset item may have been re-queued meanwhile
                if self.state.merge_queue.iter().any(|m| m.task_id == task_id) {
                    self.send_merge(&task_id);
                }
            }
        }
    }

    /// `SelectModel` → route to a backend; `DispatchTask` → grant/lock/dispatch batch.
    fn tick(&mut self) {
        for _ in 0..4 {
            let cmds =
                schedule::tick_with(&self.state, &nox_store::now_rfc3339_ms(), &mut self.memo);
            if cmds.is_empty() {
                return;
            }
            for c in cmds {
                match c {
                    Command::SelectModel {
                        task_id, exclude, ..
                    } => {
                        let Some(task) = self.state.tasks.get(&task_id).cloned() else {
                            continue;
                        };
                        let now =
                            nox_core::capacity::ts_ms(&nox_store::now_rfc3339_ms()).unwrap_or(0);
                        // a task that already has a backend asks because that one is saturated
                        let current = task
                            .model_id
                            .clone()
                            .filter(|_| self.state.router_decisions.contains_key(&task_id));
                        let picked = match &current {
                            Some(_) => {
                                backends::reroute(&self.backends, &self.state, &task, &exclude, now)
                            }
                            None => {
                                backends::select(&self.backends, &self.state, &task, &exclude, now)
                            }
                        };
                        match picked {
                            Some(b) => {
                                let id = b.id.clone();
                                let reason = match &current {
                                    Some(old) => format!("rerouted: `{old}` saturated or held"),
                                    None => "backend with most free slots".into(),
                                };
                                self.emit_task(
                                    &task_id,
                                    None,
                                    vec![EventPayload::ModelSelected {
                                        model_id: id,
                                        level: task.level.clamp(1, 5),
                                        edit_format: EditFormat::WholeFile,
                                        candidates_k: 1,
                                        reasons: vec![reason],
                                        rng_seed: 0,
                                    }],
                                );
                            }
                            // nothing better: keep waiting for the current backend
                            None if current.is_some() => {}
                            None => self.emit_task(
                                &task_id,
                                None,
                                vec![EventPayload::TaskBlocked {
                                    reason: Some(format!(
                                        "no enabled backend accepts kind `{}`",
                                        backends::kind_str(task.kind)
                                    )),
                                }],
                            ),
                        }
                    }
                    Command::DispatchTask {
                        task_id,
                        base_commit,
                        grants,
                    } => {
                        let Some(task) = self.state.tasks.get(&task_id).cloned() else {
                            continue;
                        };
                        let mut events = vec![EventPayload::GrantIssued {
                            task_id: task_id.clone(),
                            resources: grants.clone(),
                        }];
                        if !task.locks.is_empty() {
                            events.push(EventPayload::LockAcquired {
                                task_id: task_id.clone(),
                                locks: task.locks.clone(),
                            });
                        }
                        events.push(EventPayload::TaskDispatched {
                            executor_id: task.model_id.clone().unwrap_or_default(),
                            resources_granted: grants,
                            base_commit,
                        });
                        self.emit_task(&task_id, None, events);
                    }
                    _ => {}
                }
            }
            if self.fatal.is_some() {
                return;
            }
        }
    }

    fn sample_resources(&mut self, force: bool) {
        if !force && self.last_sample.elapsed() < Duration::from_secs(5) {
            return;
        }
        self.last_sample = Instant::now();
        let free = crate::free_ram_mb();
        let prev = self.state.resource_snapshot.free_ram_mb;
        let min = self.state.config.min_free_ram_mb;
        let crossed = (free >= min) != (prev >= min);
        if force || crossed || free.abs_diff(prev) > 512 {
            let endpoints: serde_json::Value = self
                .backends
                .iter()
                .map(|b| {
                    (
                        b.id.clone(),
                        json!({"slots":b.slots,"in_use":schedule::slots_in_use(&self.state,&b.id)}),
                    )
                })
                .collect::<serde_json::Map<_, _>>()
                .into();
            let cmds = self.emit(vec![(
                None,
                None,
                EventPayload::ResourceSample {
                    free_ram_mb: free,
                    cpu_load_pct: None,
                    endpoints,
                },
            )]);
            self.handle(cmds);
        }
    }

    /// While waiting for RAM: sample every tick, but log a sample only when it ends the wait.
    /// Logging every tick wrote about 300 `ResourceSample` events per minute of waiting.
    fn sample_while_waiting(&mut self) {
        let mut s = self.state.clone();
        s.resource_snapshot.free_ram_mb = crate::free_ram_mb();
        s.resource_snapshot.sample_seq = u64::MAX; // a new sample covers every grant so far
        if !ram_low(&s) {
            self.sample_resources(true);
        }
    }

    /// Requests from other `nox` invocations while this run holds the writer lock, one per line:
    /// `pause`, `pause-hard`, `retry <task>`, `abandon <task>`.
    fn control(&mut self) {
        let path = self.root.join(CONTROL_FILE);
        let Ok(text) = std::fs::read_to_string(&path) else {
            return;
        };
        let _ = std::fs::remove_file(&path);
        for line in text.lines() {
            let mut w = line.split_whitespace();
            match (w.next(), w.next()) {
                (Some("pause"), _) => self.pause_now(false),
                (Some("pause-hard"), _) => self.pause_now(true),
                (Some(cmd @ ("retry" | "abandon")), Some(task)) => {
                    let name = if cmd == "retry" {
                        UserCommandName::Retry
                    } else {
                        UserCommandName::Abandon
                    };
                    let cmds = self.emit(vec![(
                        None,
                        None,
                        EventPayload::UserCommand {
                            name,
                            args: json!({"task_id":task}),
                        },
                    )]);
                    self.handle(cmds);
                    self.cancel_stale_workers();
                    let status = self
                        .state
                        .tasks
                        .get(task)
                        .map(|t| enum_str(&t.status))
                        .unwrap_or_default();
                    self.line(
                        json!({"type":"user_command","command":cmd,"task_id":task,"status":status}),
                        format!("{cmd} {task}: now {status}"),
                    );
                }
                _ => {}
            }
        }
    }

    /// Workers whose attempt is no longer the task's live attempt are told to stop.
    fn cancel_stale_workers(&self) {
        for ((task, attempt), w) in &self.workers {
            let live = self
                .state
                .tasks
                .get(task)
                .and_then(|t| t.in_flight.as_ref())
                .map(|a| a.attempt)
                == Some(*attempt);
            if !live {
                w.cancel.store(true, Ordering::SeqCst);
            }
        }
    }

    /// Backoff and circuit events that follow a worker batch (spec 2.11.3 INFRA row, 8.9): an
    /// endpoint failure schedules a backoff (unless the provider sent Retry-After), the n-th in a
    /// row opens the circuit, a failed half-open probe reopens it, a good probe closes it.
    fn capacity_events(
        &mut self,
        task_id: &str,
        mut events: Vec<EventPayload>,
    ) -> Vec<EventPayload> {
        let Some(endpoint) = self.state.tasks.get(task_id).and_then(|t| {
            t.in_flight
                .as_ref()
                .map(|a| a.model_id.clone())
                .filter(|m| !m.is_empty())
                .or_else(|| t.model_id.clone())
        }) else {
            return events;
        };
        let health = self
            .state
            .endpoints
            .get(&endpoint)
            .cloned()
            .unwrap_or_default();
        let now = nox_core::capacity::ts_ms(&nox_store::now_rfc3339_ms()).unwrap_or(0);
        let half_open = health.open_until_ms.map(|u| now >= u).unwrap_or(false);
        let p = self.cfg.parallel.clone();
        let failed = events.iter().find_map(|e| match e {
            EventPayload::FailureClassified {
                class: FailureClass::Infra,
                signature,
                ..
            } if nox_core::capacity::endpoint_failure(signature) => Some(signature.clone()),
            _ => None,
        });
        if let Some(sig) = failed {
            let n = health.failures + 1;
            let retry_after = events
                .iter()
                .any(|e| matches!(e, EventPayload::BackoffScheduled { .. }));
            let step = (n as usize - 1).min(p.backoff_s.len().saturating_sub(1));
            let base_ms = p.backoff_s.get(step).copied().unwrap_or(0) * 1000;
            if !retry_after && base_ms > 0 {
                let nanos = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.subsec_nanos() as u64)
                    .unwrap_or(0);
                events.push(EventPayload::BackoffScheduled {
                    target: endpoint.clone(),
                    delay_ms: base_ms + base_ms * (nanos % 21) / 100,
                    reason: sig,
                });
            }
            let trips = health.open_until_ms.is_none()
                && p.circuit_failures > 0
                && n >= p.circuit_failures;
            if trips || half_open {
                events.push(EventPayload::ModelCircuitOpened {
                    model_id: endpoint.clone(),
                });
                self.line(
                    json!({"type":"circuit_opened","endpoint":endpoint,"failures":n,"open_s":p.circuit_open_s}),
                    format!(
                        "⚠ backend `{endpoint}` failed {n} time(s) in a row: no new attempts there for {}s; its tasks move to other backends that accept them",
                        p.circuit_open_s
                    ),
                );
            }
        } else if half_open
            && events.iter().any(|e| {
                matches!(e, EventPayload::AttemptFinished { status, .. } if *status != AdapterRunStatus::Crashed)
            })
        {
            events.push(EventPayload::ModelCircuitClosed {
                model_id: endpoint.clone(),
            });
            self.line(
                json!({"type":"circuit_closed","endpoint":endpoint}),
                format!("backend `{endpoint}` answered again: circuit closed"),
            );
        }
        events
    }

    /// Every ready task waits on a held endpoint and nothing runs: after `stall_timeout_s`, notify
    /// and pause (spec 8.9 endpoint failure).
    fn capacity_stall(&mut self) {
        let now = nox_core::capacity::ts_ms(&nox_store::now_rfc3339_ms()).unwrap_or(0);
        let ready: Vec<(String, Option<nox_core::capacity::Hold>)> = self
            .state
            .tasks
            .values()
            .filter(|t| t.in_flight.is_none() && t.ready(&self.state.tasks))
            .map(|t| {
                let hold = t
                    .model_id
                    .as_deref()
                    .and_then(|m| nox_core::capacity::hold(&self.state, m, now, 0));
                (t.id.clone(), hold)
            })
            .collect();
        if ready.is_empty() || ready.iter().any(|(_, h)| h.is_none()) {
            self.capacity_wait_since = None;
            return;
        }
        let since = *self.capacity_wait_since.get_or_insert_with(Instant::now);
        if since.elapsed() < Duration::from_secs(self.state.config.stall_timeout_s.max(1)) {
            return;
        }
        self.capacity_wait_since = None;
        let why: Vec<String> = ready
            .iter()
            .map(|(t, h)| format!("{t}: {}", h.map(|h| h.name()).unwrap_or("")))
            .collect();
        self.line(
            json!({"type":"capacity_stall","waiting":why}),
            format!(
                "⚠ no backend can take the ready tasks ({}); pausing — `nox resume` continues",
                why.join(", ")
            ),
        );
        self.pause_now(false);
    }

    fn pause_now(&mut self, hard: bool) {
        let cmds = self.emit(vec![(
            None,
            None,
            EventPayload::UserCommand {
                name: UserCommandName::Pause,
                args: json!({"hard":hard}),
            },
        )]);
        self.handle(cmds);
        if hard {
            self.cancel_running("hard pause");
        }
        self.line(
            json!({"type":"pausing","hard":hard}),
            if hard {
                "pausing now: running attempts cancelled (not counted)"
            } else {
                "pausing: no new dispatch; running attempts and merges finish first"
            },
        );
    }

    fn interrupt(&mut self) {
        self.interrupted = true;
        let cmds = self.emit(vec![(
            None,
            None,
            EventPayload::UserCommand {
                name: UserCommandName::Pause,
                args: json!({"hard":true,"reason":"interrupted"}),
            },
        )]);
        self.handle(cmds);
        self.cancel_running("interrupted");
        self.line(
            json!({"type":"pausing","hard":true,"reason":"interrupted"}),
            "interrupted: running attempts cancelled (not counted); continue with `nox resume`",
        );
    }

    /// Cancel every live attempt and return its task to `ready` without counting.
    fn cancel_running(&mut self, reason: &str) {
        let live: Vec<(String, u32)> = self.workers.keys().cloned().collect();
        for (task, attempt) in live {
            if let Some(w) = self.workers.get(&(task.clone(), attempt)) {
                w.cancel.store(true, Ordering::SeqCst);
            }
            let in_flight = self
                .state
                .tasks
                .get(&task)
                .and_then(|t| t.in_flight.as_ref())
                .map(|a| a.attempt)
                == Some(attempt);
            let pre_merge = self
                .state
                .tasks
                .get(&task)
                .map(|t| matches!(t.status, TaskStatus::Running | TaskStatus::Verifying))
                .unwrap_or(false);
            if in_flight && pre_merge {
                self.emit_task(
                    &task,
                    None,
                    vec![EventPayload::TaskReady {
                        reason: Some(reason.into()),
                    }],
                );
            }
        }
    }

    /// After a restart: nothing is running, so attempts left `running`/`verifying` go back to
    /// `ready` (not counted); verified/queued work is (re-)enqueued; foreign worktrees are removed.
    fn reconcile(&mut self) {
        let tasks: Vec<(String, TaskStatus, bool)> = self
            .state
            .tasks
            .values()
            .map(|t| (t.id.clone(), t.status, t.in_flight.is_some()))
            .collect();
        let mut recovered = 0;
        for (id, status, has_attempt) in &tasks {
            match status {
                TaskStatus::Running | TaskStatus::Verifying => {
                    recovered += 1;
                    self.emit_task(
                        id,
                        None,
                        vec![EventPayload::TaskReady {
                            reason: Some("recovered after restart".into()),
                        }],
                    );
                }
                TaskStatus::Verified if *has_attempt => {
                    let a = self.state.tasks[id].in_flight.as_ref().map(|a| a.attempt);
                    let cmds = self.emit(vec![(
                        Some(id.clone()),
                        a,
                        EventPayload::MergeQueued {
                            queue_position: self.state.merge_queue.len() as u32,
                        },
                    )]);
                    self.handle(cmds);
                    self.send_merge(id);
                }
                TaskStatus::Queued | TaskStatus::Merging => self.send_merge(id),
                _ => {}
            }
        }
        // remove worktrees that belong to no live attempt / queued item (I10)
        let keep: BTreeSet<String> = self
            .state
            .tasks
            .values()
            .filter_map(|t| {
                t.in_flight
                    .as_ref()
                    .map(|a| format!("{}-a{}", t.id.replace('.', "_"), a.attempt))
            })
            .collect();
        for name in attempt::leftover_worktrees(&self.root) {
            if !keep.contains(&name) && !name.starts_with('_') {
                attempt::discard_worktree(
                    &self.root,
                    &self.root.join(".nox/worktrees").join(&name),
                    None,
                );
            }
        }
        // and branches nothing needs any more: e.g. a crash right after `IntegrationReset` was
        // logged loses the discards the reset implies
        let keep_branches: BTreeSet<&str> = self
            .state
            .tasks
            .values()
            .filter_map(|t| t.in_flight.as_ref().map(|a| a.branch.as_str()))
            .chain(self.state.merge_queue.iter().map(|m| m.branch.as_str()))
            .chain(self.state.merged.iter().map(|m| m.branch.as_str()))
            .collect();
        let stale: Vec<String> = attempt::leftover_branches(&self.root, self.run_id)
            .into_iter()
            .filter(|b| !keep_branches.contains(b.as_str()))
            .collect();
        attempt::delete_branches(&self.root, &stale);
        if recovered > 0 {
            self.line(
                json!({"type":"recovered","run_id":self.run_id,"tasks":recovered}),
                format!(
                    "recovered {recovered} interrupted attempt(s); they run again (not counted)"
                ),
            );
        }
    }

    fn idle(&self) -> bool {
        self.workers.is_empty() && self.merging.is_empty() && !self.ckpt_pending
    }

    fn main_loop(&mut self) -> i32 {
        if self.state.run.status == RunStatus::Finalizing {
            let cmds = self.finalize();
            self.handle(cmds);
        }
        loop {
            if let Some((code, _)) = &self.fatal {
                return *code;
            }
            if INTERRUPTED.swap(false, Ordering::SeqCst) && !self.interrupted {
                self.interrupt();
            }
            self.control();
            self.sample_resources(false);
            self.tick();
            if let Some((code, _)) = &self.fatal {
                return *code;
            }
            let idle = self.idle();
            match self.state.run.status {
                RunStatus::Finished => return EX_OK,
                RunStatus::Failed | RunStatus::Aborted if idle => return EX_UNRESOLVED,
                RunStatus::Paused if idle && self.interrupted => return EX_INTERRUPTED,
                RunStatus::Paused if idle && self.human_stop.is_some() => return EX_UNRESOLVED,
                RunStatus::Paused if idle => return EX_WAITING,
                // a replan was asked for and nothing is in flight any more: write what the planner
                // needs and stop until `nox plan --reply` answers it
                RunStatus::Decomposing if idle && self.state.run.replan_open.is_some() => {
                    let request = self.state.run.replan_open.clone().unwrap_or_default();
                    let path = self.write_replan_prompt();
                    let shown = path.map(|p| p.display().to_string()).unwrap_or_else(|| {
                        nox_intel::planner::prompt_path(&self.root, &request)
                            .display()
                            .to_string()
                    });
                    self.line(
                        json!({"type":"replan_requested","request_id":request,"prompt":shown}),
                        format!("replan {request}: paste {shown} into your AI chat, then `nox plan --reply <file>` and `nox resume`"),
                    );
                    self.human_stop = Some(format!(
                        "a replan waits for the planner: paste {shown} into your AI chat, then `nox plan --reply <file>` and `nox resume` (or `nox retry <task>` to cancel it)"
                    ));
                    return EX_UNRESOLVED;
                }
                RunStatus::Running if idle => {
                    if schedule::stuck(&self.state) {
                        return EX_UNRESOLVED;
                    }
                    if ram_low(&self.state) {
                        let since = *self.ram_wait_since.get_or_insert_with(Instant::now);
                        if since.elapsed() > Duration::from_secs(RAM_WAIT_S) {
                            return EX_RESOURCE_GUARD;
                        }
                        self.sample_while_waiting();
                    } else {
                        self.ram_wait_since = None;
                    }
                    self.capacity_stall();
                }
                _ => {}
            }
            match self.rx.recv_timeout(Duration::from_millis(200)) {
                Ok(m) => {
                    self.on_msg(m);
                    while let Ok(m) = self.rx.try_recv() {
                        self.on_msg(m);
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return EX_UNEXPECTED,
            }
        }
    }

    fn shutdown(&mut self) {
        for w in self.workers.values() {
            w.cancel.store(true, Ordering::SeqCst);
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        while !self.workers.is_empty() && Instant::now() < deadline {
            match self.rx.recv_timeout(Duration::from_millis(100)) {
                Ok(m) => self.on_msg(m),
                Err(_) => continue,
            }
        }
        self.merge_tx = None;
        if self.merging.is_empty() {
            if let Some(h) = self.merge_thread.take() {
                let _ = h.join();
            }
        }
    }

    fn write_report(&self, code: i32, reason: &str) -> Option<PathBuf> {
        let dir = self.root.join(".nox/reports");
        std::fs::create_dir_all(&dir).ok()?;
        let path = dir.join(format!("R{}.md", self.run_id));
        let branch = format!("nox/R{}/integration", self.run_id);
        let mut md = format!(
            "# NOX run R{}: {}\n\n- exit code: {code} ({reason})\n- integration branch: `{branch}` at `{}`\n- subagents: {}\n\n## Tasks\n\n| task | status | attempts (counted / total) | backend | last failure |\n|---|---|---|---|---|\n",
            self.run_id,
            enum_str(&self.state.run.status),
            short(&self.state.integration_head),
            if self.subagents.configured.is_empty() || self.subagents.configured == self.subagents.provider {
                self.subagents.provider.clone()
            } else {
                format!("{} (configured {})", self.subagents.provider, self.subagents.configured)
            },
        );
        for t in self.state.tasks.values() {
            let last = t
                .last_failure
                .as_ref()
                .map(|(c, e)| format!("{c}: {}", e.lines().next().unwrap_or("").replace('|', "/")))
                .unwrap_or_default();
            md.push_str(&format!(
                "| {} | {} | {} / {} | {} | {last} |\n",
                t.id,
                enum_str(&t.status),
                t.attempts_counted,
                t.attempts_total,
                t.model_id.clone().unwrap_or_default(),
            ));
        }
        if let Ok(rows) = self.store.merges(self.run_id) {
            md.push_str("\n## Merges (in order)\n\n");
            for r in rows {
                md.push_str(&format!(
                    "{}. {} `{}` → `{}`{}\n",
                    r.idx + 1,
                    r.task_id,
                    short(&r.old_head),
                    short(&r.new_head),
                    if r.checkpoint {
                        " (checkpoint green)"
                    } else {
                        ""
                    }
                ));
            }
        }
        let stuck: Vec<&nox_core::state::TaskState> = self
            .state
            .tasks
            .values()
            .filter(|t| matches!(t.status, TaskStatus::NeedsHuman | TaskStatus::Blocked))
            .collect();
        if !stuck.is_empty() {
            md.push_str("\n## Needs attention\n\n");
            for t in stuck {
                md.push_str(&format!(
                    "- **{}** is {}. See `nox explain {}`; then `nox retry {}` or `nox abandon {}`.\n",
                    t.id,
                    enum_str(&t.status),
                    t.id,
                    t.id,
                    t.id
                ));
            }
        }
        md.push_str("\n## Take the result\n\nNOX never touches your branch. Review and merge it yourself:\n\n```\n");
        md.push_str(&format!(
            "git log --oneline {branch}\ngit diff HEAD...{branch}\ngit merge --ff-only {branch}   # on your branch\n```\n"
        ));
        atomic_write(&path, md.as_bytes()).ok()?;
        Some(path)
    }

    fn summary(&mut self, code: i32) {
        let mut by: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for t in self.state.tasks.values() {
            by.entry(enum_str(&t.status))
                .or_default()
                .push(t.id.clone());
        }
        let status = enum_str(&self.state.run.status);
        let counts: Vec<String> = by.iter().map(|(k, v)| format!("{k}={}", v.len())).collect();
        let reason = match code {
            EX_OK => "all tasks merged".to_string(),
            EX_WAITING => "paused; continue with `nox resume`".to_string(),
            EX_INTERRUPTED => "interrupted; continue with `nox resume`".to_string(),
            EX_UNRESOLVED if self.human_stop.is_some() => {
                self.human_stop.clone().unwrap_or_default()
            }
            EX_UNRESOLVED => {
                let waiting: Vec<String> = self
                    .state
                    .tasks
                    .values()
                    .filter(|t| t.split_request.is_some())
                    .map(|t| t.id.clone())
                    .collect();
                if waiting.is_empty() {
                    "some tasks need a human (see `nox tasks`); the rest are merged".to_string()
                } else {
                    format!(
                        "{} wait(s) for a split reply (`nox plan --reply <file>`, then `nox resume`); the rest are merged",
                        waiting.join(", ")
                    )
                }
            }
            EX_RESOURCE_GUARD => "free RAM stayed below parallel.min_free_ram_mb".to_string(),
            _ => self
                .fatal
                .as_ref()
                .map(|(_, m)| m.clone())
                .unwrap_or_else(|| "stopped".into()),
        };
        self.line(
            json!({"type":"run_summary","run_id":self.run_id,"status":status,"tasks":by,"exit_code":code,"reason":reason,"integration_head":self.state.integration_head}),
            format!(
                "run R{}: {status} ({}) — {reason}; integration head {}",
                self.run_id,
                counts.join(" "),
                short(&self.state.integration_head)
            ),
        );
        if let Some(p) = self.write_report(code, &reason) {
            // `/` on every OS: the JSON line is read by scripts, and `.nox/reports/R1.md` works on Windows too
            let rel = p
                .strip_prefix(&self.root)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/");
            self.line(
                json!({"type":"report","path":rel}),
                format!("report: {rel}"),
            );
        }
    }
}

/// Free RAM is under `min_free_ram_mb`, or too low for every ready task's grant.
fn ram_low(s: &State) -> bool {
    s.resource_snapshot.free_ram_mb < s.config.min_free_ram_mb
        || nox_core::ledger::waiting_for_ram(s)
}

fn depends_transitively(s: &State, from: &str, on: &str) -> bool {
    let mut stack = vec![from.to_string()];
    let mut seen = BTreeSet::new();
    while let Some(id) = stack.pop() {
        if !seen.insert(id.clone()) {
            continue;
        }
        if let Some(t) = s.tasks.get(&id) {
            for d in &t.depends_on {
                if d == on {
                    return true;
                }
                stack.push(d.clone());
            }
        }
    }
    false
}

fn enum_str<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

fn short(c: &str) -> &str {
    &c[..c.len().min(12)]
}

fn open_writer(root: &Path) -> Result<Store, Report> {
    open_writer_waiting(root, Duration::from_secs(2))
}

fn open_writer_waiting(root: &Path, wait: Duration) -> Result<Store, Report> {
    let db = root.join(".nox").join("nox.db");
    if !db.exists() {
        return Err(Report::error(
            EX_USAGE,
            "NOT_INITIALIZED",
            "no .nox/ here; run `nox init` first",
        ));
    }
    // a writer that just crashed can hold the lock for a few milliseconds while it exits
    let deadline = Instant::now() + wait;
    let mut opened = Store::open_writer(&db);
    while matches!(opened, Err(StoreError::StoreLocked)) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
        opened = Store::open_writer(&db);
    }
    opened.map_err(|e| match e {
        StoreError::StoreLocked => Report::error(
            EX_USAGE,
            "STORE_LOCKED",
            "another `nox run` is active in this project (use `nox status` / `nox pause`)",
        ),
        e => Report::error(EX_UNEXPECTED, e.code(), e.to_string()),
    })
}

/// `nox run` / `nox resume`: execute the accepted plan with parallel agents. Lines are streamed to
/// `out`; returns the exit code (0 all merged, 4 needs human, 5 paused, 7 resource guard).
pub fn run(root: &Path, opts: &RunOpts, resume: bool, out: &mut dyn FnMut(&Line)) -> i32 {
    match start(root, opts, resume, out) {
        Ok(code) => code,
        Err(r) => {
            for l in &r.lines {
                out(l);
            }
            r.code
        }
    }
}

fn start(
    root: &Path,
    opts: &RunOpts,
    resume: bool,
    out: &mut dyn FnMut(&Line),
) -> Result<i32, Report> {
    let store = open_writer(root)?;
    let mut cfg = Config::load_project(root)
        .map_err(|e| Report::error(EX_VALIDATION, "CONFIG", e.to_string()))?;
    if let Some(n) = opts.max_parallel {
        cfg.parallel.max_parallel_agents = n.max(1);
    }
    if let Some(p) = &opts.subagents {
        if !nox_store::SUBAGENT_PROVIDERS.contains(&p.as_str()) {
            return Err(Report::error(
                EX_USAGE,
                "PROVIDER",
                format!("unknown subagents provider `{p}`; use one of x-agents, ide, auto, off"),
            ));
        }
        cfg.subagents.provider = p.clone();
    }
    let backends = backends::resolve(&cfg);
    if backends.is_empty() {
        return Err(Report::error(
            EX_VALIDATION,
            "NO_BACKEND",
            "no enabled backend in [[agents.backends]]",
        ));
    }
    let artifacts = ArtifactStore::new(root.join(".nox/artifacts"))
        .map_err(|e| Report::error(EX_UNEXPECTED, "IO", e.to_string()))?;
    let run_id = store
        .max_run_id()
        .map_err(|e| Report::error(EX_UNEXPECTED, e.code(), e.to_string()))?;
    if run_id == 0 {
        return Err(Report::error(
            EX_USAGE,
            "NO_RUN",
            "no run yet; start one with `nox plan \"<goal>\"`",
        ));
    }
    let subagents = crate::subagents::resolve(root, &cfg);
    let core = core_config(&cfg, &backends);
    let loaded = load(&store, Some(&artifacts), run_id, core)
        .map_err(|e| Report::error(EX_UNEXPECTED, e.code(), e.to_string()))?;
    let status = loaded.state.run.status;
    match status {
        RunStatus::Running | RunStatus::Finalizing => {}
        RunStatus::Paused if resume => {}
        RunStatus::Paused => {
            return Err(Report::error(
                EX_WAITING,
                "PAUSED",
                format!("run R{run_id} is paused; continue with `nox resume`"),
            ))
        }
        RunStatus::Finished => {
            return Err(Report::new(
                EX_OK,
                vec![Line::new(
                    json!({"type":"status","run_id":run_id,"status":"finished"}),
                    format!("run R{run_id} already finished"),
                )],
            ))
        }
        other => {
            return Err(Report::error(
                EX_USAGE,
                "NOT_READY",
                format!(
                    "run R{run_id} is {}; accept a plan first (`nox plan --reply <file>`)",
                    enum_str(&other)
                ),
            ))
        }
    }
    let Some((integration_branch, integration_wt)) = loaded.integration.clone() else {
        return Err(Report::error(
            EX_UNEXPECTED,
            "NO_INTEGRATION",
            "run has no integration branch",
        ));
    };
    nox_exec::ensure_integration_checkout(root, &integration_wt, &integration_branch, None)
        .map_err(|e| Report::error(EX_UNEXPECTED, e.code(), e.to_string()))?;
    let _ = std::fs::remove_file(root.join(CONTROL_FILE));

    let (tx, rx) = mpsc::channel();
    let check_env = CheckEnv {
        allowed_programs: cfg.verification.allowed_programs.clone(),
        default_check_timeout_s: cfg.verification.default_check_timeout_s,
        flaky_rerun: cfg.verification.flaky_rerun,
        run_all_checks: cfg.verification.run_all_checks,
        shared_env: expand_root(&cfg.verification.shared_env, root),
        cache_dir: Some(root.join(".nox/cache/checks").join(format!("R{run_id}"))),
        sig: Some(Arc::new(crate::sigcheck::DesignContracts(
            loaded.contracts.clone(),
        ))),
        sem: Arc::new(Semaphore::new(cfg.parallel.max_parallel_checks as usize)),
        artifacts_dir: root.join(".nox/artifacts"),
        min_free_ram_mb: cfg.parallel.min_free_ram_mb,
        ram_wait_max: Duration::from_secs(RAM_WAIT_S),
    };
    let (merge_tx, merge_rx) = mpsc::channel();
    let mctx = MergeCtx {
        root: root.to_path_buf(),
        integration_wt,
        expected_head: loaded.state.integration_head.clone(),
        checks: check_env.clone(),
        tx: tx.clone(),
    };
    let merge_thread = std::thread::Builder::new()
        .name("nox-merge".into())
        .spawn(move || merge::consumer(mctx, merge_rx))
        .map_err(|e| Report::error(EX_UNEXPECTED, "THREAD", e.to_string()))?;
    if loaded.reset_last {
        // the reset is in the log; the crash may have come before `git reset`
        let _ = merge_tx.send(MergeMsg::Reset(loaded.state.integration_head.clone()));
    }

    let mut eng = Engine {
        root: root.to_path_buf(),
        store,
        artifacts,
        cfg,
        backends,
        subagents,
        run_id,
        state: loaded.state,
        cards: loaded.cards,
        memo: SchedMemo::default(),
        tx,
        rx,
        merge_tx: Some(merge_tx),
        merge_thread: Some(merge_thread),
        workers: BTreeMap::new(),
        deferred_discards: vec![],
        merging: BTreeSet::new(),
        check_env,
        out,
        fatal: None,
        git_errors: 0,
        stub_hits: BTreeMap::new(),
        interrupted: false,
        acceptance: loaded.acceptance,
        contracts: loaded.contracts,
        conventions: loaded.conventions,
        groups: loaded.groups,
        ckpt_pending: false,
        ckpt_n: 0,
        final_wanted: false,
        human_stop: None,
        last_sample: Instant::now(),
        ram_wait_since: None,
        capacity_wait_since: None,
    };
    let cap = eng.state.config.max_parallel_agents;
    let names: Vec<String> = eng
        .backends
        .iter()
        .map(|b| format!("{}×{}", b.id, b.slots))
        .collect();
    eng.line(
        json!({"type":"run_started","run_id":run_id,"goal":loaded.goal,"max_parallel":cap,"backends":names,
               "subagents":eng.subagents.provider}),
        format!(
            "run R{run_id}: {} task(s), up to {cap} in parallel on {}; subagents: {}",
            eng.state.tasks.len(),
            names.join(", "),
            eng.subagents.provider
        ),
    );
    for w in eng.subagents.warnings.clone() {
        eng.line(
            json!({"type":"subagents_warning","message":w}),
            format!("warning: {w}"),
        );
    }
    if !eng.subagents.is_empty() {
        let map: Vec<String> = eng
            .subagents
            .by_kind
            .iter()
            .map(|(k, c)| format!("{}={}", backends::kind_str(*k), c.id))
            .collect();
        eng.line(
            json!({"type":"subagents","provider":eng.subagents.provider,"charters":map}),
            format!("subagents: {}", map.join(" ")),
        );
    }
    if status == RunStatus::Paused {
        let cmds = eng.emit(vec![(
            None,
            None,
            EventPayload::RunResumed {
                reason: Some("nox resume".into()),
            },
        )]);
        eng.handle(cmds);
    }
    eng.sample_resources(true);
    eng.reconcile();
    let code = eng.main_loop();
    eng.shutdown();
    eng.summary(code);
    Ok(code)
}

/// `nox pause [--hard]`: signal the live run, or pause the latest run directly when none is active.
pub fn pause(root: &Path, hard: bool) -> Report {
    // no waiting: a held lock means a live run, which reads the control file
    match open_writer_waiting(root, Duration::ZERO) {
        Ok(mut store) => {
            let run_id = store.max_run_id().unwrap_or(0);
            if run_id == 0 {
                return Report::error(EX_USAGE, "NO_RUN", "no run to pause");
            }
            let r = store.append(vec![NewEvent {
                run_id,
                ts: nox_store::now_rfc3339_ms(),
                task_id: None,
                attempt: None,
                candidate: None,
                payload: EventPayload::UserCommand {
                    name: UserCommandName::Pause,
                    args: json!({"hard":hard}),
                },
            }]);
            let _ = store.flush();
            match r {
                Ok(_) => Report::new(
                    EX_OK,
                    vec![Line::new(
                        json!({"type":"paused","run_id":run_id}),
                        format!("run R{run_id} paused; continue with `nox resume`"),
                    )],
                ),
                Err(e) => Report::error(EX_UNEXPECTED, e.code(), e.to_string()),
            }
        }
        Err(r) if r.lines[0].json["code"] == "STORE_LOCKED" => {
            let text = if hard { "pause-hard" } else { "pause" };
            match send_control(root, text) {
                Ok(()) => Report::new(
                    EX_OK,
                    vec![Line::new(
                        json!({"type":"pause_requested","hard":hard}),
                        if hard {
                            "pause requested: running attempts are cancelled now"
                        } else {
                            "pause requested: running attempts and merges finish first"
                        },
                    )],
                ),
                Err(e) => Report::error(EX_UNEXPECTED, "IO", e.to_string()),
            }
        }
        Err(r) => r,
    }
}

fn open_reader(root: &Path) -> Result<(Store, Config), Report> {
    let db = root.join(".nox").join("nox.db");
    if !db.exists() {
        return Err(Report::error(
            EX_USAGE,
            "NOT_INITIALIZED",
            "no .nox/ here; run `nox init` first",
        ));
    }
    let store = Store::open_readonly(&db)
        .map_err(|e| Report::error(EX_UNEXPECTED, e.code(), e.to_string()))?;
    let cfg = Config::load_project(root).unwrap_or_default();
    Ok((store, cfg))
}

fn latest(root: &Path) -> Result<Loaded, Report> {
    let (store, cfg) = open_reader(root)?;
    let run_id = store
        .max_run_id()
        .map_err(|e| Report::error(EX_UNEXPECTED, e.code(), e.to_string()))?;
    if run_id == 0 {
        return Err(Report::error(EX_USAGE, "NO_RUN", "no run yet"));
    }
    let backends = backends::resolve(&cfg);
    load(&store, None, run_id, core_config(&cfg, &backends))
        .map_err(|e| Report::error(EX_UNEXPECTED, e.code(), e.to_string()))
}

/// `nox tasks`: one line per task (status, attempts, backend, dependencies).
pub fn tasks(root: &Path) -> Report {
    let l = match latest(root) {
        Ok(l) => l,
        Err(r) => return r,
    };
    let mut lines = vec![Line::new(
        json!({"type":"tasks_header","run_id":l.run_id}),
        format!(
            "{:<8} {:<12} {:>8} {:<14} depends_on",
            "task", "status", "attempts", "backend"
        ),
    )];
    let mut ts: Vec<_> = l.state.tasks.values().collect();
    ts.sort_by_key(|t| t.seq);
    for t in ts {
        let backend = t.model_id.clone().unwrap_or_else(|| "-".into());
        lines.push(Line::new(
            json!({"type":"task","task_id":t.id,"status":t.status,"attempts_counted":t.attempts_counted,"attempts_total":t.attempts_total,"backend":t.model_id,"depends_on":t.depends_on,"locks":t.locks,"split_request":t.split_request,"replan_request":t.replan_request}),
            format!(
                "{:<8} {:<12} {:>3}/{:<4} {:<14} {}{}",
                t.id,
                enum_str(&t.status),
                t.attempts_counted,
                t.attempts_total,
                backend,
                t.depends_on.join(","),
                if t.split_request.is_some() {
                    "  (waits for a split reply)"
                } else if t.replan_request.is_some() {
                    "  (asked for a replan)"
                } else {
                    ""
                }
            ),
        ));
    }
    Report::new(EX_OK, lines)
}

/// `nox status` for a run that reached execution: counts per status, running attempts, head.
pub fn status(root: &Path) -> Option<Report> {
    let l = latest(root).ok()?;
    if !matches!(
        l.state.run.status,
        RunStatus::Running
            | RunStatus::Paused
            | RunStatus::Finalizing
            | RunStatus::Finished
            | RunStatus::Failed
            | RunStatus::Aborted
    ) || l.state.tasks.is_empty()
    {
        return None;
    }
    let mut by: BTreeMap<String, u32> = BTreeMap::new();
    for t in l.state.tasks.values() {
        *by.entry(enum_str(&t.status)).or_default() += 1;
    }
    let running: Vec<String> = l
        .state
        .tasks
        .values()
        .filter(|t| t.is_active())
        .map(|t| {
            format!(
                "{}({}{})",
                t.id,
                enum_str(&t.status),
                t.model_id
                    .as_ref()
                    .map(|m| format!(" on {m}"))
                    .unwrap_or_default()
            )
        })
        .collect();
    let live = Store::writer_active(root.join(".nox/nox.db"));
    let status = enum_str(&l.state.run.status);
    let counts: Vec<String> = by.iter().map(|(k, v)| format!("{k}={v}")).collect();
    Some(Report::new(
        EX_OK,
        vec![Line::new(
            json!({"type":"status","state":"run","run_id":l.run_id,"status":status,"goal":l.goal,"tasks":by,"active":running,"integration_head":l.state.integration_head,"process_active":live}),
            format!(
                "run R{}: {status}{} — {}\n  tasks: {}\n  active: {}\n  integration head: {}",
                l.run_id,
                if live { " (nox run active)" } else { "" },
                l.goal,
                counts.join(" "),
                if running.is_empty() {
                    "-".into()
                } else {
                    running.join(", ")
                },
                short(&l.state.integration_head)
            ),
        )],
    ))
}

/// Append one request line to the control file a live run polls.
fn send_control(root: &Path, line: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join(CONTROL_FILE))?;
    f.write_all(format!("{line}\n").as_bytes())
}

/// `nox retry <task>` / `nox abandon <task>`: applied by the live run, or recorded directly when
/// no run is active (continue with `nox run` / `nox resume`).
pub fn task_command(root: &Path, task: &str, retry: bool) -> Report {
    let (name, word) = if retry {
        (UserCommandName::Retry, "retry")
    } else {
        (UserCommandName::Abandon, "abandon")
    };
    match open_writer_waiting(root, Duration::ZERO) {
        Ok(mut store) => {
            let run_id = store.max_run_id().unwrap_or(0);
            if run_id == 0 {
                return Report::error(EX_USAGE, "NO_RUN", "no run yet");
            }
            let Ok(events) = store.events_since(run_id, 0, None) else {
                return Report::error(EX_UNEXPECTED, "STORE", "cannot read the event log");
            };
            let mut state = initial_state(root, run_id);
            for e in &events {
                state = step(&state, e).0;
            }
            let Some(t) = state.tasks.get(task) else {
                return Report::error(
                    EX_USAGE,
                    "NO_TASK",
                    format!("no task `{task}` in run R{run_id}"),
                );
            };
            let allowed = if retry {
                matches!(
                    t.status,
                    TaskStatus::NeedsHuman | TaskStatus::Blocked | TaskStatus::Abandoned
                )
            } else {
                !t.status.is_terminal()
            };
            if !allowed {
                return Report::error(
                    EX_USAGE,
                    "BAD_STATE",
                    format!("{task} is {}; cannot {word} it", enum_str(&t.status)),
                );
            }
            let r = store.append(vec![NewEvent {
                run_id,
                ts: nox_store::now_rfc3339_ms(),
                task_id: None,
                attempt: None,
                candidate: None,
                payload: EventPayload::UserCommand {
                    name,
                    args: json!({"task_id":task}),
                },
            }]);
            let _ = store.flush();
            match r {
                Ok(_) => Report::new(
                    EX_OK,
                    vec![Line::new(
                        json!({"type":"user_command","command":word,"task_id":task,"run_id":run_id}),
                        format!("{word} {task} recorded; continue with `nox run` (or `nox resume` if paused)"),
                    )],
                ),
                Err(e) => Report::error(EX_UNEXPECTED, e.code(), e.to_string()),
            }
        }
        Err(r) if r.lines[0].json["code"] == "STORE_LOCKED" => {
            match send_control(root, &format!("{word} {task}")) {
                Ok(()) => Report::new(
                    EX_OK,
                    vec![Line::new(
                        json!({"type":"user_command_requested","command":word,"task_id":task}),
                        format!("{word} {task} sent to the running `nox run`"),
                    )],
                ),
                Err(e) => Report::error(EX_UNEXPECTED, "IO", e.to_string()),
            }
        }
        Err(r) => r,
    }
}

fn read_log(root: &Path) -> Result<(Store, i64, Vec<Event>), Report> {
    let db = root.join(".nox/nox.db");
    let store = Store::open_readonly(&db).map_err(|_| {
        Report::error(
            EX_USAGE,
            "NOT_INITIALIZED",
            "no .nox/ here; run `nox init` first",
        )
    })?;
    let run_id = store.max_run_id().unwrap_or(0);
    if run_id == 0 {
        return Err(Report::error(EX_USAGE, "NO_RUN", "no run yet"));
    }
    let events = store
        .events_since(run_id, 0, None)
        .map_err(|e| Report::error(EX_UNEXPECTED, e.code(), e.to_string()))?;
    Ok((store, run_id, events))
}

/// `nox explain <task>`: what happened to one task, attempt by attempt, and what to do next.
pub fn explain(root: &Path, task: &str) -> Report {
    let (_store, run_id, events) = match read_log(root) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let mut state = initial_state(root, run_id);
    for e in &events {
        state = step(&state, e).0;
    }
    let Some(t) = state.tasks.get(task).cloned() else {
        return Report::error(
            EX_USAGE,
            "NO_TASK",
            format!("no task `{task}` in run R{run_id}"),
        );
    };
    let mut lines = vec![Line::new(
        json!({"type":"task","task_id":task,"status":t.status,"attempts_counted":t.attempts_counted,
               "attempts_total":t.attempts_total,"rung":t.rung,"level":t.level,"depends_on":t.depends_on,
               "backend":t.model_id}),
        format!(
            "{task}: {} — {} counted / {} total attempt(s), ladder R{}, level {}{}",
            enum_str(&t.status),
            t.attempts_counted,
            t.attempts_total,
            t.rung,
            t.level,
            if t.depends_on.is_empty() {
                String::new()
            } else {
                format!(", depends on {}", t.depends_on.join(", "))
            }
        ),
    )];
    for e in events.iter().filter(|e| e.task_id.as_deref() == Some(task)) {
        let a = e
            .attempt
            .map(|a| format!("attempt {a}: "))
            .unwrap_or_default();
        let human = match &e.payload {
            EventPayload::TaskDispatched {
                executor_id,
                base_commit,
                ..
            } => {
                format!("{a}dispatched on {executor_id} from {}", short(base_commit))
            }
            EventPayload::AttemptFinished {
                status, summary, ..
            } => format!(
                "{a}agent finished ({}){}",
                enum_str(status),
                summary
                    .as_ref()
                    .map(|s| format!(": {s}"))
                    .unwrap_or_default()
            ),
            EventPayload::ChecksFinished {
                phase,
                all_passed,
                failed_check_ids,
                ..
            } => format!(
                "{a}{} checks {}",
                enum_str(phase),
                if *all_passed {
                    "green".to_string()
                } else {
                    format!("red: {}", failed_check_ids.join(", "))
                }
            ),
            EventPayload::FailureClassified {
                class,
                evidence_excerpt,
                ..
            } => format!(
                "{a}failed: {} — {}",
                nox_core::classify::class_name(*class),
                evidence_excerpt.lines().next().unwrap_or("")
            ),
            EventPayload::LadderAdvanced {
                from_rung, to_rung, ..
            } => {
                format!("ladder R{from_rung} → R{to_rung}")
            }
            EventPayload::EdgeAdded {
                other_id, reason, ..
            } => {
                format!("now waits for {other_id} ({reason})")
            }
            EventPayload::MergeFailed { reason, .. } => {
                format!("{a}merge failed ({})", enum_str(reason))
            }
            EventPayload::MergeSucceeded { new_head, .. } => {
                format!("{a}merged → {}", short(new_head))
            }
            EventPayload::TaskBlocked { reason } => {
                format!(
                    "blocked{}",
                    reason
                        .as_ref()
                        .map(|r| format!(": {r}"))
                        .unwrap_or_default()
                )
            }
            EventPayload::TaskReady { reason: Some(r) } => format!("back to ready: {r}"),
            _ => continue,
        };
        lines.push(Line::new(
            json!({"type":"event","seq":e.seq,"kind":e.payload.kind_str(),"attempt":e.attempt,"text":human}),
            format!("  #{} {human}", e.seq),
        ));
    }
    let blockers: Vec<String> = t
        .depends_on
        .iter()
        .filter(|d| {
            state
                .tasks
                .get(*d)
                .map(|x| x.status != TaskStatus::Done)
                .unwrap_or(false)
        })
        .map(|d| format!("{d} ({})", enum_str(&state.tasks[d].status)))
        .collect();
    let advice = match (&t.split_request, t.status) {
        (None, _) if t.replan_request.is_some() => format!(
            "asked for a replan: paste {} into your AI chat, then `nox plan --reply <file>` and `nox resume` (or `nox retry {task}` to cancel it)",
            nox_intel::planner::prompt_path(root, t.replan_request.as_deref().unwrap_or_default()).display()
        ),
        (Some(request), _) => format!(
            "waits for a split: paste {} into your AI chat, then `nox plan --reply <file>` and `nox resume` (or `nox retry {task}` to try it again unsplit)",
            nox_intel::planner::prompt_path(root, request).display()
        ),
        (None, TaskStatus::NeedsHuman) => format!(
            "needs a human: fix the cause (see the last failure), then `nox retry {task}`, or `nox abandon {task}`"
        ),
        (None, TaskStatus::Superseded) => {
            "replaced: split into smaller tasks or swapped out by a replan".into()
        }
        (None, _) => match t.status {
            TaskStatus::Blocked => format!("blocked by {}; fix or abandon those first", blockers.join(", ")),
            TaskStatus::Pending if !blockers.is_empty() => format!("waiting for {}", blockers.join(", ")),
            TaskStatus::Done => "merged into the integration branch".into(),
            _ => "in progress".into(),
        },
    };
    if let Some((class, evidence)) = &t.last_failure {
        lines.push(Line::new(
            json!({"type":"last_failure","class":class,"evidence":evidence}),
            format!("last failure ({class}):\n{}", evidence.trim()),
        ));
    }
    lines.push(Line::new(
        json!({"type":"advice","text":advice}),
        advice.clone(),
    ));
    Report::new(EX_OK, lines)
}

/// The state a run's log folds from: the project's core config and the starting cap.
pub fn initial_state(root: &Path, run_id: i64) -> State {
    let cfg = Config::load_project(root).unwrap_or_default();
    let mut s = State::new(run_id);
    s.config = core_config(&cfg, &backends::resolve(&cfg));
    s.run.dynamic_cap = s.config.max_parallel_agents;
    if let (Ok(store), Ok(artifacts)) = (
        Store::open_readonly(root.join(".nox/nox.db")),
        ArtifactStore::new(root.join(".nox/artifacts")),
    ) {
        let events = store.events_since(run_id, 0, None).unwrap_or_default();
        s.config.frozen = stub_paths(&events, Some(&artifacts));
    }
    s
}

/// All invariants for the latest run: the log checks (`nox_core::invariants`: I1–I4, I8, I9 and
/// reducer violations) plus I10 once the run has finished (no attempt worktree or branch left).
pub fn check_invariants(root: &Path) -> Result<(i64, Vec<String>), Report> {
    let (_store, run_id, events) = read_log(root)?;
    let initial = initial_state(root, run_id);
    let mut out: Vec<String> = nox_core::invariants::check(&initial, &events)
        .iter()
        .map(|v| v.to_string())
        .collect();
    let finished = events
        .iter()
        .any(|e| matches!(e.payload, EventPayload::RunFinished { .. }));
    if finished {
        let wts = nox_exec::attempt::leftover_worktrees(root);
        if !wts.is_empty() {
            out.push(format!("I10: worktrees left: {}", wts.join(", ")));
        }
        let brs = nox_exec::attempt::leftover_branches(root, run_id);
        if !brs.is_empty() {
            out.push(format!("I10: branches left: {}", brs.join(", ")));
        }
    }
    Ok((run_id, out))
}

/// `nox replay`: fold the event log from scratch twice; both folds must agree (I9) and raise no
/// invariant violation.
pub fn replay(root: &Path) -> Report {
    let (_store, run_id, events) = match read_log(root) {
        Ok(x) => x,
        Err(r) => return r,
    };
    // the reducer reads nox.toml limits (attempt budgets, overlap rule), so fold with them
    let initial = initial_state(root, run_id);
    let fold = || {
        let mut s = initial.clone();
        let mut cmds = Vec::new();
        let mut violations = Vec::new();
        for e in &events {
            let (ns, c) = step(&s, e);
            for cmd in &c {
                if let Command::Notify { message, .. } = cmd {
                    if message.starts_with("InvariantViolation") {
                        violations.push(format!("#{}: {message}", e.seq));
                    }
                }
            }
            cmds.push(c);
            s = ns;
        }
        (s, cmds, violations)
    };
    let (a, ca, violations) = fold();
    let (b, cb, _) = fold();
    let deterministic = a == b && ca == cb;
    let recorded = events
        .iter()
        .filter(|e| matches!(e.payload, EventPayload::InvariantViolation { .. }))
        .count();
    let checked = check_invariants(root).map(|(_, v)| v).unwrap_or_default();
    // the checker includes recorded and fold-time reducer violations and determinism (I9)
    let ok = deterministic && violations.is_empty() && recorded == 0 && checked.is_empty();
    let mut by: BTreeMap<String, usize> = BTreeMap::new();
    for t in a.tasks.values() {
        *by.entry(enum_str(&t.status)).or_default() += 1;
    }
    let counts: Vec<String> = by.iter().map(|(k, v)| format!("{k}={v}")).collect();
    let mut lines = vec![Line::new(
        json!({"type":"replay","run_id":run_id,"events":events.len(),"status":a.run.status,
               "deterministic":deterministic,"invariant_violations":checked.len(),
               "tasks":by,"integration_head":a.integration_head}),
        format!(
            "replayed {} event(s) of R{run_id}: {} ({}); deterministic: {}; invariant violations: {}",
            events.len(),
            enum_str(&a.run.status),
            counts.join(" "),
            if deterministic { "yes" } else { "NO" },
            checked.len()
        ),
    )];
    for v in &checked {
        lines.push(Line::new(
            json!({"type":"violation","message":v}),
            v.clone(),
        ));
    }
    Report::new(if ok { EX_OK } else { EX_UNEXPECTED }, lines)
}
