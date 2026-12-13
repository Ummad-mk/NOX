//! Phase 4a.7: checkpoints in a detached worktree, bisect to the culprit merge, integration reset
//! (culprit reruns, later merges are re-queued), final acceptance, the run report, and the
//! explain / retry / abandon / replay commands.

mod common;
use common::*;
use nox_protocol::*;
use serde_json::{json, Value};
use std::process::Command;

const CHILD_DIR: &str = "NOX_TEST_CHILD_DIR";

/// Body of the child process for the crash test (see `failures.rs`).
#[test]
fn child_runner() {
    let Ok(dir) = std::env::var(CHILD_DIR) else {
        return;
    };
    let code = nox_runtime::exec::run(
        std::path::Path::new(&dir),
        &nox_runtime::exec::RunOpts::default(),
        false,
        &mut |l| println!("{}", l.json),
    );
    std::process::exit(code);
}

fn of_type<'a>(lines: &'a [Value], ty: &str) -> Vec<&'a Value> {
    lines.iter().filter(|l| l["type"] == ty).collect()
}

/// T1's check reads T2's file, so T2 can pass its own checks and still break T1: only a
/// checkpoint sees it. T2's second attempt is fine.
fn culprit_project(name: &str) -> (Proj, i64) {
    culprit_project_with(name, 3)
}

fn culprit_project_with(name: &str, slots: u32) -> (Proj, i64) {
    let p = project(name, &[]);
    p.config_with(slots, "checkpoint_every_merges = 3", ALLOW_SH);
    p.script(json!({
        "T1": [writes(50, &[("a.txt", "a\n")])],
        "T2": [writes(400, &[("b.txt", "BROKEN\n")]), writes(50, &[("b.txt", "OK\n")])],
        "T3": [writes(900, &[("c.txt", "c\n")])],
    }));
    let mut t1 = task("T1", &["a.txt"], &[]);
    t1.checks.push(sh_check(
        "T1-reads-b",
        "if grep -q BROKEN b.txt 2>/dev/null; then echo 'b.txt is BROKEN'; exit 1; fi",
    ));
    let run = p.seed(vec![
        t1,
        task("T2", &["b.txt"], &[]),
        task("T3", &["c.txt"], &[]),
    ]);
    (p, run)
}

fn assert_culprit_run_finished(p: &Proj, run: i64, lines: &[Value]) {
    let t = p.tasks();
    assert_eq!(t["T2"].0, "done");
    assert_eq!(t["T2"].1, 1, "the culprit's attempt counts");
    assert_eq!(p.show(run, "b.txt").as_deref(), Some("OK\n"));
    assert_eq!(p.show(run, "a.txt").as_deref(), Some("a\n"));
    assert_eq!(p.show(run, "c.txt").as_deref(), Some("c\n"));
    let subjects = git(&p.dir, &["log", "--format=%s", &p.integration_branch(run)]);
    for task in ["T1", "T2", "T3"] {
        let n = subjects
            .lines()
            .filter(|s| s.starts_with(&format!("nox: {task} ")))
            .count();
        assert_eq!(n, 1, "{task} in history {n} times\n{subjects}\n{lines:#?}");
    }
}

#[test]
fn red_checkpoint_bisects_resets_and_reruns_only_the_culprit() {
    let (p, run) = culprit_project("bisect");
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    let resets = of_type(&lines, "integration_reset");
    assert_eq!(resets.len(), 1, "{lines:#?}");
    assert_eq!(resets[0]["culprit"], "T2");
    assert_eq!(resets[0]["requeued"], json!(["T3"]));
    assert_culprit_run_finished(&p, run, &lines);
    let t = p.tasks();
    assert_eq!(t["T3"], ("done".into(), 0, 1), "re-queued, not re-run");
    assert_eq!(t["T1"], ("done".into(), 0, 1));
    let store = nox_runtime::Store::open_readonly(p.dir.join(".nox/nox.db")).unwrap();
    let rows = store.merges(run).unwrap();
    let order: Vec<&str> = rows.iter().map(|r| r.task_id.as_str()).collect();
    assert_eq!(
        order,
        ["T1", "T3", "T2"],
        "reset dropped T2 and T3, then both merged again"
    );
    assert!(
        rows.iter().all(|r| r.checkpoint),
        "final acceptance marks every merge"
    );
    // the bisect probed T2's merge and T1's merge, in throwaway worktrees
    let events = store.events_since(run, 0, None).unwrap();
    let steps = events
        .iter()
        .filter(|e| matches!(e.payload, EventPayload::BisectStep { .. }))
        .count();
    assert_eq!(steps, 2);
    assert!(p.leftover_worktrees().iter().all(|w| w == "_integration"));
    assert_eq!(nox_runtime::exec::replay(&p.dir).code, 0);
}

#[test]
fn crash_right_after_the_reset_is_logged_finishes_the_reset_on_restart() {
    let (p, run) = culprit_project("bisect-crash");
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child_runner", "--nocapture", "--test-threads=1"])
        .env(CHILD_DIR, &p.dir)
        .env(nox_runtime::planning::FAULT_ENV, "IntegrationReset")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(137));
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    assert_culprit_run_finished(&p, run, &lines);
}

#[test]
fn completing_a_group_runs_a_checkpoint_and_frees_its_branches() {
    let p = project("group", &[]);
    p.config_with(2, "checkpoint_every_merges = 100", "");
    p.script(json!({
        "T1": [writes(50, &[("a.txt", "a\n")])],
        "T2": [writes(50, &[("b.txt", "b\n")])],
        "T3": [writes(1500, &[("c.txt", "c\n")])],
    }));
    let run = p.seed_plan(
        vec![
            task("T1", &["a.txt"], &[]),
            task("T2", &["b.txt"], &[]),
            task("T3", &["c.txt"], &["T1"]),
        ],
        vec![("G1", vec!["T1", "T2"], vec![]), ("G2", vec!["T3"], vec![])],
        vec![],
    );
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    let started = of_type(&lines, "checkpoint_started");
    // G1 completes mid-run; G2's last merge makes the run final, and final acceptance covers it
    assert_eq!(started.len(), 2, "G1, final: {lines:#?}");
    assert_eq!(started[0]["final"], false);
    assert_eq!(started[0]["merges"], 2);
    assert_eq!(started[1]["final"], true);
    // once green, merged attempt branches are deleted
    assert!(
        nox_exec::attempt::leftover_branches(&p.dir, run).is_empty(),
        "{:?}",
        nox_exec::attempt::leftover_branches(&p.dir, run)
    );
}

#[test]
fn green_final_acceptance_finishes_and_writes_the_report() {
    let p = project("final-ok", &[]);
    p.config(2, ALLOW_SH);
    p.script(json!({"T1": [writes(20, &[("a.txt", "a\n")])]}));
    let run = p.seed_plan(
        vec![task("T1", &["a.txt"], &[])],
        vec![("G1", vec!["T1"], vec![])],
        vec![Acceptance {
            id: "A1".into(),
            description: "a.txt exists".into(),
            argv: vec!["sh".into(), "-c".into(), "test -f a.txt".into()],
            timeout_s: 10,
        }],
    );
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    assert!(of_type(&lines, "checkpoint_passed")
        .iter()
        .any(|l| l["final"] == true));
    let report = of_type(&lines, "report");
    assert_eq!(report[0]["path"], format!(".nox/reports/R{run}.md"));
    let md = std::fs::read_to_string(p.dir.join(format!(".nox/reports/R{run}.md"))).unwrap();
    assert!(md.contains("finished"), "{md}");
    assert!(md.contains("| T1 | done | 0 / 1 |"), "{md}");
    assert!(
        md.contains(&format!("git merge --ff-only nox/R{run}/integration")),
        "{md}"
    );
    assert_eq!(git(&p.dir, &["rev-parse", "--abbrev-ref", "HEAD"]), "main");
}

#[test]
fn red_final_acceptance_with_no_culprit_needs_a_human() {
    let p = project("final-red", &[]);
    p.config(2, ALLOW_SH);
    p.script(json!({"T1": [writes(20, &[("a.txt", "a\n")])]}));
    let run = p.seed_plan(
        vec![task("T1", &["a.txt"], &[])],
        vec![("G1", vec!["T1"], vec![])],
        vec![Acceptance {
            id: "A1".into(),
            description: "never satisfied".into(),
            argv: vec!["sh".into(), "-c".into(), "test -f never.txt".into()],
            timeout_s: 10,
        }],
    );
    let (code, lines) = p.run(None);
    assert_eq!(code, 4, "{lines:#?}");
    let failed = of_type(&lines, "checkpoint_failed");
    assert!(failed[0]["reason"]
        .as_str()
        .unwrap()
        .contains("final acceptance failed"));
    let md = std::fs::read_to_string(p.dir.join(format!(".nox/reports/R{run}.md"))).unwrap();
    assert!(md.contains("final acceptance failed"), "{md}");
}

#[test]
fn explain_then_retry_or_abandon_a_task_that_needs_a_human() {
    let p = project("retry", &[]);
    p.config(2, "[limits]\nmax_attempts_per_task = 1\n");
    p.script(json!({
        "T1": [{"delay_ms": 10, "summary": "could not find the module"}, writes(10, &[("a.txt", "a\n")])],
        "T2": [writes(10, &[("b.txt", "b\n")])],
        "T3": [{"delay_ms": 10, "summary": "nope"}],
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

    let r = nox_runtime::exec::explain(&p.dir, "T1");
    assert_eq!(r.code, 0);
    let text: Vec<String> = r.lines.iter().map(|l| l.human.clone()).collect();
    let all = text.join("\n");
    assert!(all.contains("needs_human"), "{all}");
    assert!(all.contains("EDIT_APPLY_FAILED"), "{all}");
    assert!(all.contains("nox retry T1"), "{all}");
    let r = nox_runtime::exec::explain(&p.dir, "T2");
    assert!(
        r.lines.last().unwrap().human.contains("T1"),
        "{:?}",
        r.lines
    );

    assert_eq!(nox_runtime::exec::task_command(&p.dir, "T3", false).code, 0);
    assert_eq!(nox_runtime::exec::task_command(&p.dir, "T1", true).code, 0);
    // retrying a finished task is refused
    assert_eq!(nox_runtime::exec::task_command(&p.dir, "T3", true).code, 0);
    assert_eq!(nox_runtime::exec::task_command(&p.dir, "T3", false).code, 0);
    let (code, lines) = p.run(None);
    // T3 was retried then abandoned again; T1 and its dependent T2 now merge
    assert_eq!(code, 0, "{lines:#?}");
    let t = p.tasks();
    assert_eq!(t["T1"].0, "done");
    assert_eq!(t["T2"].0, "done");
    assert_eq!(t["T3"].0, "abandoned");
    let r = nox_runtime::exec::task_command(&p.dir, "T1", true);
    assert_eq!(r.code, 2, "done tasks cannot be retried");
    let r = nox_runtime::exec::replay(&p.dir);
    assert_eq!(r.code, 0, "{:?}", r.lines[0].json);
    assert_eq!(r.lines[0].json["deterministic"], true);
}

/// S10, sequential variant: with one agent slot the same culprit is found, reset and rerun.
#[test]
fn red_checkpoint_with_one_agent_slot_blames_the_same_culprit() {
    let (p, run) = culprit_project_with("bisect-seq", 1);
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    let resets = of_type(&lines, "integration_reset");
    assert_eq!(resets.len(), 1, "{lines:#?}");
    assert_eq!(resets[0]["culprit"], "T2");
    assert_culprit_run_finished(&p, run, &lines);
}

/// `nox-verify` reruns plain failures only, so a timeout is the checkpoint's own to rerun: T1's check
/// times out the first time it runs in a checkpoint (or final) worktree and passes after that. T3
/// is still running when the checkpoint after T2's merge starts.
fn slow_once_project(name: &str, verification: &str) -> (Proj, i64) {
    let p = project(name, &[]);
    p.config_with(
        1,
        "checkpoint_every_merges = 2",
        &format!("{ALLOW_SH}{verification}"),
    );
    p.script(json!({
        "T1": [writes(50, &[("a.txt", "a\n")])],
        "T2": [writes(50, &[("b.txt", "b\n")])],
        "T3": [writes(900, &[("c.txt", "c\n")])],
    }));
    // 3 s: the check must also start and finish quickly on a slow CI runner
    let mut slow = sh_check(
        "T1-slow-once",
        "case \"$PWD\" in *_ckpt-*|*_final*) test -f ../../../seen && exit 0; touch ../../../seen; exec sleep 20 ;; esac",
    );
    if let Check::Command { timeout_s, .. } = &mut slow {
        *timeout_s = 3;
    }
    let mut t1 = task("T1", &["a.txt"], &[]);
    t1.checks.push(slow);
    let run = p.seed(vec![
        t1,
        task("T2", &["b.txt"], &[]),
        task("T3", &["c.txt"], &[]),
    ]);
    (p, run)
}

fn checkpoint_statuses(p: &Proj, run: i64, check: &str) -> Vec<CheckStatus> {
    let store = nox_runtime::Store::open_readonly(p.dir.join(".nox/nox.db")).unwrap();
    store
        .events_since(run, 0, None)
        .unwrap()
        .into_iter()
        .filter_map(|e| match e.payload {
            EventPayload::CheckFinished {
                check_id,
                phase: CheckPhase::Checkpoint,
                status,
                ..
            } if check_id == check => Some(status),
            _ => None,
        })
        .collect()
}

/// Spec 8.8 step 3: a checkpoint that is red is rerun once before anything is blamed; a check that
/// passes the second time is `flaky` and the checkpoint is green.
#[test]
fn a_timeout_at_the_checkpoint_is_rerun_and_does_not_reset() {
    let (p, run) = slow_once_project("ckpt-timeout", "");
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    assert!(
        of_type(&lines, "integration_reset").is_empty(),
        "{lines:#?}"
    );
    assert!(!of_type(&lines, "checkpoint_passed").is_empty());
    assert!(p.tasks().values().all(|(s, _, _)| s == "done"));
    let statuses = checkpoint_statuses(&p, run, "T1-slow-once");
    assert_eq!(statuses[..2], [CheckStatus::Timeout, CheckStatus::Flaky]);
}

/// Every bisect probe is rerun like the checkpoint is. T3 breaks T1's check. Bisect first probes the
/// commit after T2's merge, a tree T1's check has never run on, and the check times out there the
/// first time. Taken as "bad", bisect would blame T2 instead of T3.
#[test]
fn a_timeout_in_a_bisect_probe_is_rerun_before_it_blames_anyone() {
    let p = project("bisect-timeout", &[]);
    p.config_with(3, "checkpoint_every_merges = 3", ALLOW_SH);
    p.script(json!({
        "T1": [writes(50, &[("a.txt", "a\n")])],
        "T2": [writes(400, &[("b.txt", "b\n")])],
        "T3": [writes(900, &[("c.txt", "BROKEN\n")]), writes(50, &[("c.txt", "OK\n")])],
    }));
    let mut reads_c = sh_check(
        "T1-reads-c",
        "case \"$PWD\" in *_bisect-2*) test -f ../../../seen || { touch ../../../seen; exec sleep 20; } ;; esac; \
         if grep -q BROKEN c.txt 2>/dev/null; then echo 'c.txt is BROKEN'; exit 1; fi",
    );
    if let Check::Command { timeout_s, .. } = &mut reads_c {
        *timeout_s = 3;
    }
    let mut t1 = task("T1", &["a.txt"], &[]);
    t1.checks.push(reads_c);
    let run = p.seed(vec![
        t1,
        task("T2", &["b.txt"], &[]),
        task("T3", &["c.txt"], &[]),
    ]);
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    let resets = of_type(&lines, "integration_reset");
    assert_eq!(resets.len(), 1, "{lines:#?}");
    assert_eq!(resets[0]["culprit"], "T3");
    assert!(p.tasks().values().all(|(s, _, _)| s == "done"));
    assert_eq!(p.show(run, "c.txt").as_deref(), Some("OK\n"));
}

/// `verification.flaky_rerun = 0` turns every rerun off, the checkpoint's included: the timeout is a
/// verdict, bisect probes T1's merge (where the check passes) and blames T2.
#[test]
fn flaky_rerun_zero_turns_the_checkpoint_rerun_off() {
    let (p, _run) = slow_once_project("ckpt-no-rerun", "flaky_rerun = 0\n");
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    let resets = of_type(&lines, "integration_reset");
    assert_eq!(resets.len(), 1, "{lines:#?}");
    assert_eq!(resets[0]["culprit"], "T2");
}

/// Spec 8.8: if the red checks already fail at the last green checkpoint, no merge is to blame. T1's
/// check passes for its first two runs (its merge, the first checkpoint) and fails ever after,
/// whatever the commit: the world changed, not the code. The run stops for a human instead of
/// resetting and requeueing tasks that did nothing wrong.
#[test]
fn red_checks_that_already_fail_at_the_last_green_checkpoint_need_a_human() {
    let p = project("ckpt-drift", &[]);
    p.config_with(1, "checkpoint_every_merges = 2", ALLOW_SH);
    p.script(json!({
        "T1": [writes(50, &[("a.txt", "a\n")])],
        "T2": [writes(50, &[("b.txt", "b\n")])],
        "T3": [writes(50, &[("c.txt", "c\n")])],
        "T4": [writes(50, &[("d.txt", "d\n")])],
    }));
    let mut t1 = task("T1", &["a.txt"], &[]);
    t1.checks.push(sh_check(
        "T1-drifts",
        "n=$(cat ../../../n 2>/dev/null || echo 0); n=$((n + 1)); echo $n > ../../../n; test $n -le 2",
    ));
    let run = p.seed(vec![
        t1,
        task("T2", &["b.txt"], &[]),
        task("T3", &["c.txt"], &[]),
        task("T4", &["d.txt"], &[]),
    ]);
    let (code, lines) = p.run(None);
    assert_eq!(code, 4, "{lines:#?}");
    let failed = of_type(&lines, "checkpoint_failed");
    assert!(
        failed[0]["reason"]
            .as_str()
            .unwrap()
            .contains("bisect inconclusive"),
        "{failed:#?}"
    );
    assert!(
        of_type(&lines, "integration_reset").is_empty(),
        "{lines:#?}"
    );
    assert!(p.tasks().values().all(|(s, _, _)| s == "done"));
    let store = nox_runtime::Store::open_readonly(p.dir.join(".nox/nox.db")).unwrap();
    let blamed: Vec<_> = store
        .events_since(run, 0, None)
        .unwrap()
        .into_iter()
        .filter_map(|e| match e.payload {
            EventPayload::BisectResult {
                culprit_task_id, ..
            } => Some(culprit_task_id),
            _ => None,
        })
        .collect();
    assert_eq!(blamed, [None], "bisect named nobody");
    assert!(p.leftover_worktrees().iter().all(|w| w == "_integration"));
}
