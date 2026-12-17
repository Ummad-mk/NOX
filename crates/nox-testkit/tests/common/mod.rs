//! Shared helpers for the parallel scenario suites: a throwaway git project, a mock-adapter script,
//! plans built in code, and an in-process `nox run`.
#![allow(dead_code)]

use nox_protocol::*;
use nox_testkit::mock_adapter::{read_call_log, CallLog};
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Proj {
    pub dir: PathBuf,
    pub script: PathBuf,
    pub log: PathBuf,
    _serial: std::sync::MutexGuard<'static, ()>,
}

/// Scenarios share the process-wide git mutex, so running them side by side would distort the
/// timing they assert on; each test binary runs its scenarios one at a time.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Fresh repo on `main` with `files` committed and `.nox/` initialised (ignored by git).
pub fn project(name: &str, files: &[(&str, &str)]) -> Proj {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("nox-4a-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dir = std::fs::canonicalize(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    git(&dir, &["config", "user.name", "User"]);
    git(&dir, &["config", "user.email", "user@example.com"]);
    std::fs::write(dir.join(".gitignore"), ".nox/\n").unwrap();
    std::fs::write(dir.join("README.md"), "scenario\n").unwrap();
    for (p, c) in files {
        let path = dir.join(p);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, c).unwrap();
    }
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "init"]);
    nox_runtime::open_project_store(&dir).unwrap();
    let script = dir.join(".nox/mock-script.json");
    let log = dir.join(".nox/mock-calls.jsonl");
    Proj {
        dir,
        script,
        log,
        _serial: serial,
    }
}

impl Proj {
    /// `nox.toml` using the mock adapter; `extra` is appended verbatim.
    pub fn config(&self, max_parallel: u32, extra: &str) {
        self.config_with(max_parallel, "", extra)
    }

    /// Like [`Proj::config`]; `parallel` adds lines to the `[parallel]` table.
    pub fn config_with(&self, max_parallel: u32, parallel: &str, extra: &str) {
        // no real waiting after scripted crashes unless a test asks for it
        let parallel = if parallel.contains("backoff_s") {
            parallel.to_string()
        } else {
            format!("backoff_s = [0]\n{parallel}")
        };
        let toml = format!(
            "[executor]\nadapter_cmd = [{:?}, \"--script\", {:?}]\ndefault_timeout_s = 30\n\n\
             [parallel]\nmax_parallel_agents = {max_parallel}\nmax_parallel_checks = {max_parallel}\nmin_free_ram_mb = 0\n{parallel}\n\n{extra}\n",
            env!("CARGO_BIN_EXE_mock-adapter"),
            self.script.display().to_string(),
        );
        std::fs::write(self.dir.join("nox.toml"), toml).unwrap();
    }

    /// Mock script: `tasks` is `{task_id: [step per attempt]}`; the call log is always on.
    pub fn script(&self, tasks: serde_json::Value) {
        let v = serde_json::json!({"log_file": self.log.display().to_string(), "tasks": tasks});
        std::fs::write(&self.script, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
    }

    /// Seed with explicit groups (`[(group id, task ids, integration checks)]`) and acceptance.
    pub fn seed_plan(
        &self,
        tasks: Vec<TaskCard>,
        groups: Vec<(&str, Vec<&str>, Vec<Check>)>,
        acceptance: Vec<Acceptance>,
    ) -> i64 {
        let plan = Plan {
            plan_version: 1,
            design_version: 1,
            tasks,
            groups: groups
                .into_iter()
                .map(|(id, ids, checks)| TaskGroup {
                    id: id.into(),
                    name: id.into(),
                    task_ids: ids.into_iter().map(String::from).collect(),
                    integration_checks: checks,
                })
                .collect(),
        };
        nox_runtime::testing::seed_run_with(&self.dir, "scenario", &plan, &acceptance).unwrap()
    }

    /// [`Proj::seed`] with the design's contracts and the paths of its stubs.
    pub fn seed_designed(
        &self,
        tasks: Vec<TaskCard>,
        contracts: &[Contract],
        stubs: &[&str],
    ) -> i64 {
        let ids = tasks.iter().map(|t| t.id.clone()).collect();
        let plan = Plan {
            plan_version: 1,
            design_version: 1,
            tasks,
            groups: vec![TaskGroup {
                id: "G1".into(),
                name: "all".into(),
                task_ids: ids,
                integration_checks: vec![],
            }],
        };
        nox_runtime::testing::seed_run_designed(&self.dir, "scenario", &plan, &[], contracts, stubs)
            .unwrap()
    }

    pub fn seed(&self, tasks: Vec<TaskCard>) -> i64 {
        let ids = tasks.iter().map(|t| t.id.clone()).collect();
        let plan = Plan {
            plan_version: 1,
            design_version: 1,
            tasks,
            groups: vec![TaskGroup {
                id: "G1".into(),
                name: "all".into(),
                task_ids: ids,
                integration_checks: vec![],
            }],
        };
        nox_runtime::testing::seed_run(&self.dir, "scenario", &plan).unwrap()
    }

    pub fn run(&self, max_parallel: Option<u32>) -> (i32, Vec<serde_json::Value>) {
        self.run_mode(max_parallel, false)
    }

    pub fn run_mode(
        &self,
        max_parallel: Option<u32>,
        resume: bool,
    ) -> (i32, Vec<serde_json::Value>) {
        let mut lines = Vec::new();
        let code = nox_runtime::exec::run(
            &self.dir,
            &nox_runtime::exec::RunOpts {
                max_parallel,
                ..Default::default()
            },
            resume,
            &mut |l| lines.push(l.json.clone()),
        );
        self.assert_invariants();
        (code, lines)
    }

    /// Spec 8.12 invariants over the log so far (I10 once the run has finished), and P15:
    /// `nox replay` of the log gives identical commands.
    pub fn assert_invariants(&self) {
        if let Ok((_, v)) = nox_runtime::exec::check_invariants(&self.dir) {
            assert!(v.is_empty(), "invariant violations:\n{}", v.join("\n"));
            let r = nox_runtime::exec::replay(&self.dir);
            let text: Vec<String> = r.lines.iter().map(|l| l.human.clone()).collect();
            assert_eq!(r.code, 0, "replay:\n{}", text.join("\n"));
        }
    }

    pub fn calls(&self) -> Vec<CallLog> {
        read_call_log(&self.log)
    }

    /// `task_id → (status, attempts_counted, attempts_total)` from `nox tasks`.
    pub fn tasks(&self) -> std::collections::BTreeMap<String, (String, u64, u64)> {
        nox_runtime::exec::tasks(&self.dir)
            .lines
            .iter()
            .filter(|l| l.json["type"] == "task")
            .map(|l| {
                (
                    l.json["task_id"].as_str().unwrap().to_string(),
                    (
                        l.json["status"].as_str().unwrap().to_string(),
                        l.json["attempts_counted"].as_u64().unwrap(),
                        l.json["attempts_total"].as_u64().unwrap(),
                    ),
                )
            })
            .collect()
    }

    pub fn integration_branch(&self, run_id: i64) -> String {
        format!("nox/R{run_id}/integration")
    }

    /// File content at the tip of the integration branch.
    pub fn show(&self, run_id: i64, path: &str) -> Option<String> {
        let out = Command::new("git")
            .arg("-C")
            .arg(&self.dir)
            .args([
                "show",
                &format!("{}:{path}", self.integration_branch(run_id)),
            ])
            .output()
            .unwrap();
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).to_string())
    }

    pub fn leftover_worktrees(&self) -> Vec<String> {
        nox_exec::attempt::leftover_worktrees(&self.dir)
    }
}

/// A task card writing `writes`, verified by `file_exists` on each written (non-glob) path.
pub fn task(id: &str, writes: &[&str], deps: &[&str]) -> TaskCard {
    TaskCard {
        id: id.into(),
        title: format!("task {id}"),
        kind: TaskKind::Implement,
        component: "c".into(),
        goal: format!("do {id}"),
        depends_on: deps.iter().map(|d| d.to_string()).collect(),
        conflicts_with: vec![],
        files_write: writes.iter().map(|w| w.to_string()).collect(),
        files_read: vec![],
        contracts: vec![],
        locks: vec![],
        steps: vec![],
        boundaries: vec![],
        hints: vec![],
        examples: vec![],
        pitfalls: vec![],
        checks: writes
            .iter()
            .filter(|w| !w.contains('*'))
            .enumerate()
            .map(|(i, w)| Check::FileExists {
                id: format!("{id}-c{}", i + 1),
                tier: OracleTier::O1,
                path: w.to_string(),
            })
            .collect(),
        difficulty: 2,
        est_context_tokens: 500,
        subagent: None,
        skills: vec![],
    }
}

/// One mock step writing `path` with `content` after `delay_ms`.
pub fn writes(delay_ms: u64, files: &[(&str, &str)]) -> serde_json::Value {
    let w: serde_json::Map<String, serde_json::Value> = files
        .iter()
        .map(|(p, c)| (p.to_string(), serde_json::Value::String(c.to_string())))
        .collect();
    serde_json::json!({"delay_ms": delay_ms, "write": w, "summary": "done"})
}

pub fn calls_of<'a>(calls: &'a [CallLog], task: &str) -> Vec<&'a CallLog> {
    calls.iter().filter(|c| c.task == task).collect()
}

/// A `sh -c <script>` command check (needs `sh` in `verification.allowed_programs`).
pub fn sh_check(id: &str, script: &str) -> Check {
    Check::Command {
        id: id.into(),
        tier: OracleTier::O1,
        argv: vec!["sh".into(), "-c".into(), script.into()],
        cwd: ".".into(),
        timeout_s: 10,
        expect: Expect {
            exit_code: 0,
            stdout_regex: None,
            stderr_regex_absent: None,
        },
        env: None,
    }
}

/// [`sh_check`] at tier `tier` (the plan lint wants an O3+ command check on implement tasks).
pub fn sh_check_at(id: &str, tier: OracleTier, script: &str) -> Check {
    match sh_check(id, script) {
        Check::Command {
            id,
            argv,
            cwd,
            timeout_s,
            expect,
            env,
            ..
        } => Check::Command {
            id,
            tier,
            argv,
            cwd,
            timeout_s,
            expect,
            env,
        },
        other => other,
    }
}

pub const ALLOW_SH: &str = "[verification]\nallowed_programs = [\"sh\"]\n";
