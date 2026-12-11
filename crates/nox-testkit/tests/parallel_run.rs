//! Phase 4a.4: the parallel runtime loop end to end with the mock adapter (in-process `nox run`).

mod common;
use common::*;
use nox_testkit::mock_adapter::max_concurrency;
use serde_json::json;

#[test]
fn independent_tasks_run_concurrently_and_merge_linearly() {
    let p = project("indep", &[]);
    p.config(4, "");
    // long enough that T1 is still running when T4 starts: worktrees are created one at a
    // time, about 0.9 s each on Windows
    p.script(json!({
        "T1": [writes(5000, &[("a.txt", "a\n")])],
        "T2": [writes(5000, &[("b.txt", "b\n")])],
        "T3": [writes(5000, &[("c.txt", "c\n")])],
        "T4": [writes(5000, &[("d.txt", "d\n")])],
    }));
    let run = p.seed(vec![
        task("T1", &["a.txt"], &[]),
        task("T2", &["b.txt"], &[]),
        task("T3", &["c.txt"], &[]),
        task("T4", &["d.txt"], &[]),
    ]);
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    let calls = p.calls();
    assert_eq!(calls.len(), 4, "{lines:#?}");
    assert_eq!(max_concurrency(&calls), 4, "{calls:#?}\n{lines:#?}");
    for (f, c) in [
        ("a.txt", "a\n"),
        ("b.txt", "b\n"),
        ("c.txt", "c\n"),
        ("d.txt", "d\n"),
    ] {
        assert_eq!(p.show(run, f).as_deref(), Some(c), "{f} on integration");
    }
    // fast-forward only: linear history, base + 4 task commits
    let branch = p.integration_branch(run);
    assert_eq!(git(&p.dir, &["rev-list", "--merges", &branch]), "");
    assert_eq!(
        git(&p.dir, &["rev-list", "--count", &format!("main..{branch}")]),
        "4"
    );
    assert!(p.tasks().values().all(|(s, c, _)| s == "done" && *c == 0));
    assert!(
        p.leftover_worktrees().is_empty(),
        "{:?}",
        p.leftover_worktrees()
    );
    // user's branch untouched
    assert_eq!(git(&p.dir, &["rev-list", "--count", "main"]), "1");
}

#[test]
fn dependents_start_only_after_their_dependency_merged() {
    let p = project("deps", &[]);
    p.config(4, "");
    p.script(json!({
        "T1": [writes(300, &[("base.txt", "base\n")])],
        "T2": [writes(100, &[("top.txt", "top\n")])],
        "T3": [writes(100, &[("other.txt", "o\n")])],
    }));
    let run = p.seed(vec![
        task("T1", &["base.txt"], &[]),
        task("T2", &["top.txt"], &["T1"]),
        task("T3", &["other.txt"], &[]),
    ]);
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    let calls = p.calls();
    let t1 = calls_of(&calls, "T1")[0];
    let t2 = calls_of(&calls, "T2")[0];
    assert!(t2.start_ms >= t1.end_ms, "T2 started before T1 finished");
    // T2's worktree was cut from a head that already contained T1
    let branch = p.integration_branch(run);
    let log = git(&p.dir, &["log", "--format=%s", &branch]);
    let pos = |s: &str| log.lines().position(|l| l.contains(s)).unwrap();
    assert!(pos("T2") < pos("T1"), "{log}");
    assert_eq!(p.show(run, "top.txt").as_deref(), Some("top\n"));
}

#[test]
fn overlapping_writes_and_shared_locks_never_run_together() {
    let p = project("conflicts", &[]);
    p.config(4, "");
    p.script(json!({
        "T1": [writes(1000, &[("shared.txt", "one\n")])],
        "T2": [writes(1000, &[("shared.txt", "two\n")])],
        "T3": [writes(1000, &[("x.txt", "x\n")])],
        "T4": [writes(1000, &[("y.txt", "y\n")])],
    }));
    let mut t3 = task("T3", &["x.txt"], &[]);
    t3.locks = vec!["port:8000".into()];
    let mut t4 = task("T4", &["y.txt"], &[]);
    t4.locks = vec!["port:8000".into()];
    p.seed(vec![
        task("T1", &["shared.txt"], &[]),
        task("T2", &["shared.txt"], &[]),
        t3,
        t4,
    ]);
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    let calls = p.calls();
    let pair = |a: &str, b: &str| {
        let mut v: Vec<_> = calls
            .iter()
            .filter(|c| c.task == a || c.task == b)
            .cloned()
            .collect();
        v.sort_by_key(|c| c.start_ms);
        max_concurrency(&v)
    };
    assert_eq!(pair("T1", "T2"), 1, "write overlap ran concurrently");
    assert_eq!(pair("T3", "T4"), 1, "shared lock ran concurrently");
    assert!(
        max_concurrency(&calls) >= 2,
        "unrelated tasks should overlap"
    );
}

#[test]
fn failed_attempts_retry_without_blocking_others() {
    let p = project("retry", &[]);
    p.config(3, "");
    p.script(json!({
        // attempt 1 produces nothing, attempt 2 writes outside files_write, attempt 3 is good
        "T1": [
            {"delay_ms": 50, "summary": "nothing"},
            writes(50, &[("a.txt", "a\n"), ("evil.txt", "x\n")]),
            writes(50, &[("a.txt", "a\n")])
        ],
        // infrastructure crash is retried for free
        "T2": [{"crash": true}, writes(50, &[("b.txt", "b\n")])],
        "T3": [writes(200, &[("c.txt", "c\n")])],
    }));
    let run = p.seed(vec![
        task("T1", &["a.txt"], &[]),
        task("T2", &["b.txt"], &[]),
        task("T3", &["c.txt"], &[]),
    ]);
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    let t = p.tasks();
    assert_eq!(t["T1"], ("done".into(), 2, 3));
    assert_eq!(t["T2"], ("done".into(), 0, 2), "INFRA is not counted");
    assert_eq!(t["T3"], ("done".into(), 0, 1));
    assert_eq!(p.show(run, "evil.txt"), None, "write-jail");
    let classes: Vec<&str> = lines
        .iter()
        .filter(|l| l["type"] == "attempt_failed")
        .filter_map(|l| l["class"].as_str())
        .collect();
    assert!(classes.contains(&"EDIT_APPLY_FAILED"), "{classes:?}");
    assert!(classes.contains(&"BOUNDARY_VIOLATION"), "{classes:?}");
    assert!(classes.contains(&"INFRA"), "{classes:?}");
    assert!(p.leftover_worktrees().is_empty());
}

/// `nox run` that requests a pause `after_ms` after the first dispatch (the run then holds the
/// writer lock, so the request goes through the control file).
fn run_pausing(p: &Proj, hard: bool, after_ms: u64) -> (i32, Vec<serde_json::Value>) {
    let mut lines = Vec::new();
    let mut pauser = None;
    let dir = p.dir.clone();
    let code = nox_runtime::exec::run(
        &p.dir,
        &nox_runtime::exec::RunOpts::default(),
        false,
        &mut |l| {
            if l.json["type"] == "dispatched" && pauser.is_none() {
                let dir = dir.clone();
                pauser = Some(std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(after_ms));
                    nox_runtime::exec::pause(&dir, hard)
                }));
            }
            lines.push(l.json.clone());
        },
    );
    let r = pauser.expect("nothing dispatched").join().unwrap();
    assert_eq!(
        r.lines[0].json["type"], "pause_requested",
        "{:?}",
        r.lines[0].json
    );
    (code, lines)
}

#[test]
fn soft_pause_lets_running_work_finish_then_resume_completes() {
    let p = project("softpause", &[]);
    p.config(1, "");
    p.script(json!({
        "T1": [writes(800, &[("a.txt", "a\n")])],
        "T2": [writes(100, &[("b.txt", "b\n")])],
        "T3": [writes(100, &[("c.txt", "c\n")])],
    }));
    p.seed(vec![
        task("T1", &["a.txt"], &[]),
        task("T2", &["b.txt"], &[]),
        task("T3", &["c.txt"], &[]),
    ]);
    let (code, lines) = run_pausing(&p, false, 200);
    assert_eq!(code, 5, "{lines:#?}");
    let t = p.tasks();
    assert_eq!(t["T1"].0, "done", "running attempt finished and merged");
    assert_eq!(t["T2"].0, "ready");
    // a paused run is not restarted by `nox run`
    assert_eq!(p.run(None).0, 5);
    let (code, lines) = p.run_mode(None, true);
    assert_eq!(code, 0, "{lines:#?}");
    assert!(p.tasks().values().all(|(s, _, _)| s == "done"));
}

#[test]
fn hard_pause_cancels_without_counting() {
    let p = project("hardpause", &[]);
    p.config(2, "");
    p.script(json!({
        "T1": [writes(10_000, &[("a.txt", "a\n")]), writes(50, &[("a.txt", "a\n")])],
        "T2": [writes(10_000, &[("b.txt", "b\n")]), writes(50, &[("b.txt", "b\n")])],
    }));
    p.seed(vec![
        task("T1", &["a.txt"], &[]),
        task("T2", &["b.txt"], &[]),
    ]);
    let started = std::time::Instant::now();
    let (code, lines) = run_pausing(&p, true, 300);
    assert_eq!(code, 5, "{lines:#?}");
    // cancelled, not waited for: well under the 10 s the agents would take, with room for slow
    // worktree setup and cleanup on Windows runners
    let took = started.elapsed();
    assert!(took < std::time::Duration::from_secs(8), "{took:?}");
    let t = p.tasks();
    assert_eq!(t["T1"], ("ready".into(), 0, 1));
    assert!(
        p.leftover_worktrees().is_empty(),
        "{:?}",
        p.leftover_worktrees()
    );
    let (code, lines) = p.run_mode(None, true);
    assert_eq!(code, 0, "{lines:#?}");
    assert_eq!(p.tasks()["T1"], ("done".into(), 0, 2));
}

#[test]
fn needs_human_isolates_only_its_dependents() {
    let p = project("isolate", &[]);
    p.config(2, "[limits]\nmax_attempts_per_task = 2\n");
    p.script(json!({
        "T1": [{"delay_ms": 20, "summary": "gave up"}],
        "T2": [writes(20, &[("b.txt", "b\n")])],
        "T3": [writes(20, &[("c.txt", "c\n")])],
    }));
    p.seed(vec![
        task("T1", &["a.txt"], &[]),
        task("T2", &["b.txt"], &["T1"]),
        task("T3", &["c.txt"], &[]),
    ]);
    let (code, lines) = p.run(None);
    assert_eq!(code, 4, "{lines:#?}");
    let t = p.tasks();
    assert_eq!(t["T1"].0, "needs_human");
    assert_eq!(t["T2"].0, "blocked");
    assert_eq!(t["T3"].0, "done");
}
