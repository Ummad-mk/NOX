//! Phase 4a.5: serial merge queue — fast-forward, `rebase --onto` + post-rebase checks, conflicts
//! with their partners, crash replay of a merge, divergence, git errors, `merges` rows.

mod common;
use common::*;
use nox_exec::attempt;
use nox_protocol::*;
use nox_runtime::merge::{merge_one, MergeCtx, MergeJob};
use nox_runtime::worker::{CheckEnv, Semaphore};
use serde_json::json;
use std::path::Path;
use std::sync::Arc;

fn ctx(p: &Proj, run: i64) -> MergeCtx {
    let wt = p.dir.join(".nox/worktrees/_integration");
    let head = git(&wt, &["rev-parse", "HEAD"]);
    let _ = run;
    MergeCtx {
        root: p.dir.clone(),
        integration_wt: wt,
        expected_head: head,
        checks: CheckEnv {
            allowed_programs: vec![],
            default_check_timeout_s: 10,
            flaky_rerun: 0,
            run_all_checks: false,
            shared_env: Default::default(),
            cache_dir: None,
            sig: None,
            sem: Arc::new(Semaphore::new(1)),
            artifacts_dir: p.dir.join(".nox/artifacts"),
            min_free_ram_mb: 0,
            ram_wait_max: std::time::Duration::from_secs(1),
        },
        tx: std::sync::mpsc::channel().0,
    }
}

/// An attempt branch from `base` that writes `files` and commits.
fn attempt_with(p: &Proj, run: i64, task: &str, base: &str, files: &[(&str, &str)]) -> MergeJob {
    let wt = attempt::create_worktree(&p.dir, run, task, 1, base).unwrap();
    for (f, c) in files {
        std::fs::write(wt.path.join(f), c).unwrap();
    }
    attempt::commit_attempt(&wt.path, task, 1).unwrap().unwrap();
    MergeJob {
        task_id: task.into(),
        attempt: 1,
        branch: wt.branch,
        worktree: wt.path,
        base_commit: base.into(),
        checks: vec![],
    }
}

fn kinds(ev: &[EventPayload]) -> Vec<&'static str> {
    ev.iter().map(|e| e.kind_str()).collect()
}

fn head(p: &Proj) -> String {
    git(
        &p.dir.join(".nox/worktrees/_integration"),
        &["rev-parse", "HEAD"],
    )
}

fn seeded(name: &str) -> (Proj, i64, String) {
    let p = project(name, &[("shared.txt", "base\n")]);
    p.config(2, "");
    let run = p.seed(vec![task("T1", &["shared.txt"], &[])]);
    let base = head(&p);
    (p, run, base)
}

#[test]
fn fast_forward_then_rebase_onto_new_head() {
    let (p, run, base) = seeded("ff");
    let mut c = ctx(&p, run);
    let j1 = attempt_with(&p, run, "T1", &base, &[("a.txt", "a\n")]);
    let j2 = attempt_with(&p, run, "T2", &base, &[("b.txt", "b\n")]);
    let o1 = merge_one(&mut c, &j1);
    assert_eq!(kinds(&o1.events), ["MergeStarted", "MergeSucceeded"]);
    let h1 = head(&p);
    let o2 = merge_one(&mut c, &j2);
    assert_eq!(
        kinds(&o2.events),
        [
            "MergeStarted",
            "RebaseResult",
            "ChecksFinished",
            "MergeSucceeded"
        ]
    );
    match &o2.events[3] {
        EventPayload::MergeSucceeded { old_head, new_head } => {
            assert_eq!(old_head, &h1);
            assert_eq!(new_head, &head(&p));
        }
        e => panic!("{e:?}"),
    }
    // linear: T2's commit sits directly on T1's
    assert_eq!(git(&p.dir, &["rev-parse", &format!("{}^", head(&p))]), h1);
    assert!(o2.git_error.is_none());
}

#[test]
fn conflict_names_the_merged_partner_and_leaves_the_branch_clean() {
    let (p, run, base) = seeded("conflict");
    let mut c = ctx(&p, run);
    let j1 = attempt_with(&p, run, "T1", &base, &[("shared.txt", "one\n")]);
    let j2 = attempt_with(&p, run, "T2", &base, &[("shared.txt", "two\n")]);
    assert!(merge_one(&mut c, &j1).git_error.is_none());
    let h1 = head(&p);
    let o = merge_one(&mut c, &j2);
    assert_eq!(
        kinds(&o.events),
        [
            "MergeStarted",
            "RebaseResult",
            "ConflictDetected",
            "MergeFailed"
        ]
    );
    match &o.events[2] {
        EventPayload::ConflictDetected {
            files,
            with_task_ids,
            ..
        } => {
            assert_eq!(files, &vec!["shared.txt".to_string()]);
            assert_eq!(with_task_ids, &vec!["T1".to_string()]);
        }
        e => panic!("{e:?}"),
    }
    assert!(
        o.git_error.is_none(),
        "a content conflict is not a git error"
    );
    assert_eq!(head(&p), h1, "head unchanged");
    assert_eq!(
        git(&j2.worktree, &["status", "--porcelain"]),
        "",
        "rebase aborted"
    );
}

#[test]
fn merge_replayed_after_crash_is_recorded_not_repeated() {
    let (p, run, base) = seeded("replay");
    let mut c = ctx(&p, run);
    let j1 = attempt_with(&p, run, "T1", &base, &[("a.txt", "a\n")]);
    merge_one(&mut c, &j1);
    let h1 = head(&p);
    // the fast-forward happened but `MergeSucceeded` never reached the log
    c.expected_head = base.clone();
    let o = merge_one(&mut c, &j1);
    assert_eq!(kinds(&o.events), ["MergeStarted", "MergeSucceeded"]);
    match &o.events[1] {
        EventPayload::MergeSucceeded { old_head, new_head } => {
            assert_eq!((old_head, new_head), (&base, &h1));
        }
        e => panic!("{e:?}"),
    }
    assert_eq!(head(&p), h1);
}

#[test]
fn foreign_commit_on_integration_is_divergence() {
    let (p, run, base) = seeded("diverge");
    let mut c = ctx(&p, run);
    let wt = p.dir.join(".nox/worktrees/_integration");
    std::fs::write(wt.join("intruder.txt"), "x\n").unwrap();
    git(&wt, &["add", "-A"]);
    git(&wt, &["commit", "-q", "-m", "manual"]);
    let j1 = attempt_with(&p, run, "T1", &base, &[("a.txt", "a\n")]);
    let o = merge_one(&mut c, &j1);
    assert_eq!(kinds(&o.events), ["MergeStarted", "IntegrationDiverged"]);
}

#[test]
fn missing_branch_is_a_git_error() {
    let (p, run, base) = seeded("giterr");
    let mut c = ctx(&p, run);
    let job = MergeJob {
        task_id: "T9".into(),
        attempt: 1,
        branch: format!("nox/R{run}/T9-a1"),
        worktree: attempt::attempt_worktree(&p.dir, "T9", 1),
        base_commit: base,
        checks: vec![],
    };
    let o = merge_one(&mut c, &job);
    assert!(o.git_error.is_some());
    assert_eq!(kinds(&o.events), ["MergeStarted", "MergeFailed"]);
}

#[test]
fn red_post_rebase_checks_bounce_the_item_as_integration_failure() {
    // T2 is verified against a head that still has `dep.txt`; T1 (merged first) deletes it
    let p = project("postrebase", &[("dep.txt", "needed\n")]);
    p.config(2, "[limits]\nmax_attempts_per_task = 1\n");
    p.script(json!({
        "T1": [{"delay_ms": 50, "delete": ["dep.txt"], "write": {"one.txt": "1\n"}}],
        "T2": [writes(700, &[("two.txt", "2\n")])],
    }));
    let mut t2 = task("T2", &["two.txt"], &[]);
    t2.checks.push(Check::FileExists {
        id: "T2-dep".into(),
        tier: OracleTier::O1,
        path: "dep.txt".into(),
    });
    let mut t1 = task("T1", &["dep.txt", "one.txt"], &[]);
    t1.checks
        .retain(|c| !matches!(c, Check::FileExists { path, .. } if path == "dep.txt"));
    let run = p.seed(vec![t1, t2]);
    let (code, lines) = p.run(None);
    assert_eq!(code, 4, "{lines:#?}");
    let failed: Vec<&serde_json::Value> = lines
        .iter()
        .filter(|l| l["type"] == "attempt_failed" && l["task_id"] == "T2")
        .collect();
    assert!(!failed.is_empty(), "{lines:#?}");
    assert_eq!(failed[0]["class"], "INTEGRATION_FAILURE", "{lines:#?}");
    assert_eq!(p.tasks()["T2"].0, "needs_human");
    assert_eq!(p.show(run, "two.txt"), None, "never merged");
    assert_eq!(p.show(run, "one.txt").as_deref(), Some("1\n"));
}

#[test]
fn merges_table_records_every_head_movement() {
    let p = project("mergerows", &[]);
    p.config(3, "");
    p.script(json!({
        "T1": [writes(100, &[("a.txt", "a\n")])],
        "T2": [writes(100, &[("b.txt", "b\n")])],
        "T3": [writes(100, &[("c.txt", "c\n")])],
    }));
    let run = p.seed(vec![
        task("T1", &["a.txt"], &[]),
        task("T2", &["b.txt"], &[]),
        task("T3", &["c.txt"], &[]),
    ]);
    assert_eq!(p.run(None).0, 0);
    let store = nox_runtime::Store::open_readonly(p.dir.join(".nox/nox.db")).unwrap();
    let rows = store.merges(run).unwrap();
    assert_eq!(rows.len(), 3);
    for w in rows.windows(2) {
        assert_eq!(w[0].new_head, w[1].old_head, "chained head movements");
    }
    assert_eq!(rows.last().unwrap().new_head, head(&p));
    let a = store.attempts(run, "T1").unwrap();
    assert_eq!(a.len(), 1);
    assert_eq!(a[0].status.as_deref(), Some("merged"));
    assert!(Path::new(&p.dir).exists());
}
