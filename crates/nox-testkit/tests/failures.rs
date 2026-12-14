//! Phase 4a.6: failure handling — ladder R0–R2/R7 with the previous failure in the next prompt,
//! free INFRA restarts, timeout and stall, missing adapter (ENV), dependency discovery from a
//! stub, Ctrl-C (exit 130), and crash recovery at every step of the pipeline (fault injection).

mod common;
use common::*;
use nox_protocol::*;
use serde_json::{json, Value};
use std::process::Command;
use std::time::{Duration, Instant};

const CHILD_DIR: &str = "NOX_TEST_CHILD_DIR";

/// Not a test of its own: the body of the child process the crash / Ctrl-C tests start, so the
/// fault injector (`std::process::exit`) and SIGINT hit a real process.
#[test]
fn child_runner() {
    let Ok(dir) = std::env::var(CHILD_DIR) else {
        return;
    };
    nox_runtime::exec::install_interrupt_handler();
    let resume = std::env::var("NOX_TEST_CHILD_RESUME").is_ok();
    let code = nox_runtime::exec::run(
        std::path::Path::new(&dir),
        &nox_runtime::exec::RunOpts::default(),
        resume,
        &mut |l| println!("{}", l.json),
    );
    std::process::exit(code);
}

fn child(p: &Proj, env: &[(&str, &str)]) -> Command {
    let mut c = Command::new(std::env::current_exe().unwrap());
    c.args(["--exact", "child_runner", "--nocapture", "--test-threads=1"])
        .env(CHILD_DIR, &p.dir)
        .env_remove(nox_runtime::planning::FAULT_ENV);
    for (k, v) in env {
        c.env(k, v);
    }
    c
}

fn of_type<'a>(lines: &'a [Value], ty: &str, task: &str) -> Vec<&'a Value> {
    lines
        .iter()
        .filter(|l| l["type"] == ty && l["task_id"] == task)
        .collect()
}

fn prompt(p: &Proj, run: i64, task: &str, attempt: u32) -> String {
    std::fs::read_to_string(
        p.dir
            .join(".nox/prompts")
            .join(format!("R{run}-{task}-a{attempt}.md")),
    )
    .unwrap()
}

#[test]
fn no_changes_climbs_r0_then_succeeds_with_the_failure_in_the_prompt() {
    let p = project("ladder-ok", &[]);
    p.config(1, "");
    p.script(json!({"T1": [
        {"delay_ms": 10, "summary": "I looked around"},
        writes(10, &[("a.txt", "a\n")]),
    ]}));
    let run = p.seed(vec![task("T1", &["a.txt"], &[])]);
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    let ladder = of_type(&lines, "ladder", "T1");
    assert_eq!(ladder.len(), 1, "{lines:#?}");
    assert_eq!(
        (ladder[0]["from"].as_u64(), ladder[0]["to"].as_u64()),
        (Some(0), Some(0))
    );
    assert_eq!(p.tasks()["T1"], ("done".into(), 1, 2));
    assert!(!prompt(&p, run, "T1", 1).contains("Previous attempt"));
    let second = prompt(&p, run, "T1", 2);
    assert!(second.contains("Previous attempt"), "{second}");
    assert!(second.contains("EDIT_APPLY_FAILED"), "{second}");
}

#[test]
fn repeated_failures_reach_r7_and_only_that_task_needs_a_human() {
    let p = project("ladder-r7", &[]);
    p.config(2, "[limits]\nmax_attempts_per_task = 3\n");
    p.script(json!({
        "T1": [{"delay_ms": 10, "summary": "nothing"}],
        "T2": [writes(10, &[("b.txt", "b\n")])],
        "T3": [writes(10, &[("c.txt", "c\n")])],
    }));
    p.seed(vec![
        task("T1", &["a.txt"], &[]),
        task("T2", &["b.txt"], &[]),
        task("T3", &["c.txt"], &["T1"]),
    ]);
    let (code, lines) = p.run(None);
    assert_eq!(code, 4, "{lines:#?}");
    let rungs: Vec<u64> = of_type(&lines, "ladder", "T1")
        .iter()
        .map(|l| l["to"].as_u64().unwrap())
        .collect();
    // R0 (edit format); the same signature twice escalates past R2 to R3 (wider context, acted on
    // since 5a.11a); the third failure reaches the attempt cap → R7
    assert_eq!(rungs, [0, 3, 7]);
    let t = p.tasks();
    assert_eq!(t["T1"], ("needs_human".into(), 3, 3));
    assert_eq!(t["T2"].0, "done", "independent work is unaffected");
    assert_eq!(
        t["T3"].0, "blocked",
        "dependents of a needs-human task are blocked"
    );
}

#[test]
fn adapter_crash_is_a_free_restart() {
    let p = project("infra", &[]);
    p.config(1, "");
    p.script(json!({"T1": [{"crash": true}, writes(10, &[("a.txt", "a\n")])]}));
    p.seed(vec![task("T1", &["a.txt"], &[])]);
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    assert_eq!(of_type(&lines, "attempt_failed", "T1")[0]["class"], "INFRA");
    assert!(
        of_type(&lines, "ladder", "T1").is_empty(),
        "INFRA does not climb"
    );
    assert_eq!(p.tasks()["T1"], ("done".into(), 0, 2));
}

#[test]
fn stalled_adapter_is_cancelled_as_timeout() {
    let p = project("stall", &[]);
    p.config(1, "[limits]\nstall_timeout_s = 1\n");
    p.script(json!({"T1": [{"delay_ms": 20000}, writes(10, &[("a.txt", "a\n")])]}));
    p.seed(vec![task("T1", &["a.txt"], &[])]);
    let t0 = Instant::now();
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    assert!(t0.elapsed() < Duration::from_secs(12), "{:?}", t0.elapsed());
    let f = of_type(&lines, "attempt_failed", "T1");
    assert_eq!(f[0]["class"], "TIMEOUT");
    assert_eq!(p.tasks()["T1"], ("done".into(), 1, 2));
}

#[test]
fn hung_adapter_hits_the_backend_timeout() {
    let p = project("timeout", &[]);
    let mock = env!("CARGO_BIN_EXE_mock-adapter");
    p.config(
        1,
        &format!(
            "[[agents.backends]]\nid = \"mock\"\ncommand = [{mock:?}, \"--script\", {:?}]\ntimeout_s = 1\n",
            p.script.display().to_string()
        ),
    );
    p.script(json!({"T1": [{"hang": true}, writes(10, &[("a.txt", "a\n")])]}));
    p.seed(vec![task("T1", &["a.txt"], &[])]);
    let t0 = Instant::now();
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    assert!(t0.elapsed() < Duration::from_secs(15), "{:?}", t0.elapsed());
    assert_eq!(
        of_type(&lines, "attempt_failed", "T1")[0]["class"],
        "TIMEOUT"
    );
}

#[test]
fn missing_adapter_program_is_env_and_needs_a_human() {
    let p = project("env", &[]);
    std::fs::write(
        p.dir.join("nox.toml"),
        "[executor]\nadapter_cmd = [\"/nonexistent/nox-agent\"]\n\n[parallel]\nmin_free_ram_mb = 0\n",
    )
    .unwrap();
    p.seed(vec![task("T1", &["a.txt"], &[])]);
    let (code, lines) = p.run(None);
    assert_eq!(code, 4, "{lines:#?}");
    assert_eq!(of_type(&lines, "attempt_failed", "T1")[0]["class"], "ENV");
    assert_eq!(p.tasks()["T1"], ("needs_human".into(), 0, 1));
}

#[test]
fn agent_without_credentials_is_env_and_other_tasks_still_merge() {
    let p = project("agentenv", &[]);
    p.config(2, "");
    p.script(json!({
        "T1": [{"rpc_error": {"code": nox_protocol::rpc_error::AGENT_ENV, "message": "This API key has expired"}}],
        "T2": [writes(0, &[("b.txt", "b")])],
    }));
    p.seed(vec![
        task("T1", &["a.txt"], &[]),
        task("T2", &["b.txt"], &[]),
    ]);
    let (code, lines) = p.run(None);
    assert_eq!(code, 4, "{lines:#?}");
    let f = &of_type(&lines, "attempt_failed", "T1")[0];
    assert_eq!(f["class"], "ENV");
    assert_eq!(p.tasks()["T1"].0, "needs_human");
    assert_eq!(p.tasks()["T2"].0, "done");
    assert_eq!(
        p.calls().iter().filter(|c| c.task == "T1").count(),
        1,
        "ENV is not retried"
    );
}

#[test]
fn calling_an_unfinished_stub_adds_a_dependency_without_counting() {
    // T2's check fails while lib.txt is still T1's stub; T1 is slow, so T2 finishes first
    let p = project("stub", &[("lib.txt", "raise NotImplementedError\n")]);
    p.config(2, "[verification]\nallowed_programs = [\"sh\"]\n");
    p.script(json!({
        "T1": [writes(2500, &[("lib.txt", "real\n")])],
        "T2": [writes(50, &[("b.txt", "b\n")])],
    }));
    let mut t2 = task("T2", &["b.txt"], &[]);
    t2.checks.push(Check::Command {
        id: "T2-uses-lib".into(),
        tier: OracleTier::O1,
        argv: vec![
            "sh".into(),
            "-c".into(),
            "if grep -H NotImplementedError lib.txt; then exit 1; fi".into(),
        ],
        cwd: ".".into(),
        timeout_s: 10,
        expect: Expect {
            exit_code: 0,
            stdout_regex: None,
            stderr_regex_absent: None,
        },
        env: None,
    });
    let run = p.seed(vec![task("T1", &["lib.txt"], &[]), t2]);
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    let d = of_type(&lines, "dependency_discovered", "T2");
    assert_eq!(d.len(), 1, "{lines:#?}");
    assert_eq!(d[0]["depends_on"], "T1");
    assert!(of_type(&lines, "attempt_failed", "T2").is_empty());
    assert_eq!(p.tasks()["T2"], ("done".into(), 0, 2));
    let order: Vec<&str> = lines
        .iter()
        .filter(|l| l["type"] == "merged")
        .map(|l| l["task_id"].as_str().unwrap())
        .collect();
    assert_eq!(order, ["T1", "T2"]);
    assert_eq!(p.show(run, "b.txt").as_deref(), Some("b\n"));
}

// POSIX `kill -INT`: Windows has no way to send one process's Ctrl-C to another from a test
#[cfg(unix)]
#[test]
fn ctrl_c_cancels_pauses_and_exits_130() {
    let p = project("sigint", &[]);
    p.config(2, "");
    p.script(json!({
        "T1": [writes(4000, &[("a.txt", "a\n")]), writes(10, &[("a.txt", "a\n")])],
        "T2": [writes(4000, &[("b.txt", "b\n")]), writes(10, &[("b.txt", "b\n")])],
    }));
    p.seed(vec![
        task("T1", &["a.txt"], &[]),
        task("T2", &["b.txt"], &[]),
    ]);
    let mut c = child(&p, &[])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = c.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        use std::io::BufRead;
        for l in std::io::BufReader::new(stdout)
            .lines()
            .map_while(Result::ok)
        {
            if l.contains("\"dispatched\"") {
                let _ = tx.send(());
            }
        }
    });
    for _ in 0..2 {
        rx.recv_timeout(Duration::from_secs(20))
            .expect("agents never started");
    }
    std::thread::sleep(Duration::from_millis(700));
    let sent = Command::new("kill")
        .args(["-INT", &c.id().to_string()])
        .status()
        .unwrap();
    assert!(sent.success());
    let t1 = Instant::now();
    let status = c.wait().unwrap();
    assert_eq!(status.code(), Some(130));
    assert!(t1.elapsed() < Duration::from_secs(3), "{:?}", t1.elapsed());
    let t = p.tasks();
    assert_eq!(t["T1"], ("ready".into(), 0, 1), "cancelled, not counted");
    assert_eq!(t["T2"], ("ready".into(), 0, 1));
    let (code, lines) = p.run_mode(None, true);
    assert_eq!(code, 0, "{lines:#?}");
}

/// Crash right after each kind of event, restart, and finish with every task merged exactly once.
#[test]
fn crash_at_any_step_recovers_and_merges_each_task_once() {
    for fault in [
        "TaskDispatched",
        "WorktreeCreated",
        "AttemptStarted",
        "ChecksFinished",
        "MergeQueued",
        "MergeStarted",
        "MergeSucceeded",
    ] {
        let p = project(&format!("fault-{fault}"), &[]);
        p.config(2, "");
        p.script(json!({
            "T1": [writes(300, &[("a.txt", "a\n")])],
            "T2": [writes(300, &[("b.txt", "b\n")])],
            "T3": [writes(100, &[("c.txt", "c\n")])],
        }));
        let run = p.seed(vec![
            task("T1", &["a.txt"], &[]),
            task("T2", &["b.txt"], &[]),
            task("T3", &["c.txt"], &["T1"]),
        ]);
        let out = child(&p, &[(nox_runtime::planning::FAULT_ENV, fault)])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(137), "{fault}: did not crash");
        let (code, lines) = p.run(None);
        assert_eq!(code, 0, "{fault}: {lines:#?}");
        for t in ["T1", "T2", "T3"] {
            assert_eq!(p.tasks()[t].0, "done", "{fault}: {t}");
        }
        let subjects = git(&p.dir, &["log", "--format=%s", &p.integration_branch(run)]);
        for t in ["T1", "T2", "T3"] {
            let n = subjects
                .lines()
                .filter(|s| s.starts_with(&format!("nox: {t} ")))
                .count();
            assert_eq!(n, 1, "{fault}: {t} merged {n} times\n{subjects}");
        }
        assert!(
            p.leftover_worktrees().iter().all(|w| w.starts_with('_')),
            "{fault}: {:?}",
            p.leftover_worktrees()
        );
    }
}
