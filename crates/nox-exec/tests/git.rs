//! `nox-exec::git` against scratch repos. Exit codes compared to docs/FACTS.md F6
//! (worktree on checked-out branch → 128, rebase conflict → 1, non-ff `merge --ff-only` → 128,
//! dirty `worktree remove` → 128).

use nox_exec::git::{self, GitError};
use std::path::{Path, PathBuf};

const AUTHOR: &str = "NOX Test <nox-test@localhost>";

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nox-git-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::canonicalize(&dir).unwrap()
}

fn repo(name: &str) -> PathBuf {
    let dir = scratch(name);
    git::init(&dir, "main").unwrap();
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
    git::commit_all(&dir, "c0", Some(AUTHOR)).unwrap();
    dir
}

fn write_commit(dir: &Path, file: &str, content: &str, msg: &str) -> String {
    std::fs::write(dir.join(file), content).unwrap();
    git::commit_all(dir, msg, Some(AUTHOR)).unwrap()
}

fn exit_code(e: GitError) -> i32 {
    match e {
        GitError::NonZero { exit_code, .. } => exit_code,
        other => panic!("expected NonZero, got {other:?}"),
    }
}

#[test]
fn commit_rev_parse_status_ls_files() {
    let dir = repo("basic");
    let head = git::rev_parse(&dir, "HEAD").unwrap();
    assert_eq!(head.len(), 40);
    assert_eq!(git::status_porcelain(&dir).unwrap(), "");
    std::fs::write(dir.join("b.txt"), "b\n").unwrap();
    assert!(git::status_porcelain(&dir).unwrap().contains("?? b.txt"));
    let c1 = git::commit_all(&dir, "c1", Some(AUTHOR)).unwrap();
    assert_ne!(c1, head);
    assert_eq!(git::ls_files(&dir).unwrap(), vec!["a.txt", "b.txt"]);
    // nothing to commit → nonzero
    assert!(git::commit_all(&dir, "empty", Some(AUTHOR)).is_err());
    let author = git::run(&dir, &["log", "-1", "--format=%an <%ae>|%cn <%ce>"]).unwrap();
    assert_eq!(
        author.stdout.trim(),
        "NOX Test <nox-test@localhost>|NOX Test <nox-test@localhost>"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn diff_name_only_numstat_is_ancestor() {
    let dir = repo("diff");
    let c0 = git::rev_parse(&dir, "HEAD").unwrap();
    let c1 = write_commit(&dir, "a.txt", "one\ntwo\nthree\n", "c1");
    assert_eq!(git::diff_name_only(&dir, &c0, &c1).unwrap(), vec!["a.txt"]);
    assert_eq!(
        git::diff_numstat(&dir, &c0, &c1).unwrap(),
        vec![(2, 0, "a.txt".to_string())]
    );
    assert!(git::is_ancestor(&dir, &c0, &c1).unwrap());
    assert!(!git::is_ancestor(&dir, &c1, &c0).unwrap());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn worktree_add_list_remove_prune_and_branch_delete() {
    let dir = repo("wt");
    let wts = dir.join(".nox").join("worktrees");
    std::fs::create_dir_all(&wts).unwrap();
    let wt = wts.join("t1");
    let head = git::rev_parse(&dir, "HEAD").unwrap();

    git::worktree_add(&dir, &wt, "nox/R1/T1-a1", true, &head).unwrap();
    assert!(wt.join("a.txt").exists());
    assert!(git::worktree_list(&dir).unwrap().contains("nox/R1/T1-a1"));

    // F6: a branch already checked out in another worktree → 128
    let wt2 = wts.join("t1-again");
    let e = git::worktree_add(&dir, &wt2, "nox/R1/T1-a1", false, "").unwrap_err();
    assert_eq!(exit_code(e), 128);

    // detached worktree (checkpoints)
    let det = wts.join("_ckpt-1");
    git::worktree_add_detached(&dir, &det, &head).unwrap();
    git::worktree_remove(&dir, &det, false).unwrap();

    // F6: dirty worktree remove → 128; --force → 0
    std::fs::write(wt.join("dirty.txt"), "x").unwrap();
    let e = git::worktree_remove(&dir, &wt, false).unwrap_err();
    assert_eq!(exit_code(e), 128);
    git::worktree_remove(&dir, &wt, true).unwrap();
    assert!(!wt.exists());

    // prune after a worktree directory vanished
    let wt3 = wts.join("t3");
    git::worktree_add(&dir, &wt3, "nox/R1/T3-a1", true, &head).unwrap();
    std::fs::remove_dir_all(&wt3).unwrap();
    git::worktree_prune(&dir).unwrap();
    assert!(!git::worktree_list(&dir).unwrap().contains("nox/R1/T3-a1"));

    git::branch_delete(&dir, "nox/R1/T1-a1", true).unwrap();
    git::branch_delete(&dir, "nox/R1/T3-a1", true).unwrap();
    assert!(git::branch_delete(&dir, "nox/R1/T1-a1", true).is_err());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn rebase_conflict_then_abort_and_clean_rebase() {
    let dir = repo("rebase");
    let base = git::rev_parse(&dir, "HEAD").unwrap();
    git::run(&dir, &["checkout", "-q", "-b", "feature"]).unwrap();
    write_commit(&dir, "a.txt", "feature\n", "feature edit");
    git::run(&dir, &["checkout", "-q", "main"]).unwrap();
    write_commit(&dir, "a.txt", "main\n", "main edit");
    git::run(&dir, &["checkout", "-q", "feature"]).unwrap();

    // F6: conflict → exit 1; abort → 0 and branch restored
    let before = git::rev_parse(&dir, "HEAD").unwrap();
    let out = git::rebase(&dir, "main");
    assert_eq!(out.exit_code, 1, "{}", out.stderr);
    git::rebase_abort(&dir).unwrap();
    assert_eq!(git::rev_parse(&dir, "HEAD").unwrap(), before);

    // F6: invalid upstream → 128 (not a conflict)
    assert_eq!(git::rebase(&dir, "no-such-ref").exit_code, 128);

    // clean rebase of a non-conflicting branch → 0
    git::run(&dir, &["checkout", "-q", "-b", "other", &base]).unwrap();
    write_commit(&dir, "other.txt", "o\n", "other");
    assert_eq!(git::rebase(&dir, "main").exit_code, 0);
    let main = git::rev_parse(&dir, "main").unwrap();
    assert!(git::is_ancestor(&dir, &main, "HEAD").unwrap());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn merge_ff_only_ff_and_non_ff() {
    let dir = repo("ff");
    let base = git::rev_parse(&dir, "HEAD").unwrap();
    git::run(&dir, &["branch", "ahead"]).unwrap();
    git::run(&dir, &["checkout", "-q", "ahead"]).unwrap();
    let tip = write_commit(&dir, "b.txt", "b\n", "ahead");
    git::run(&dir, &["checkout", "-q", "main"]).unwrap();

    git::merge_ff_only(&dir, "ahead").unwrap();
    assert_eq!(git::rev_parse(&dir, "HEAD").unwrap(), tip);

    // diverge: main moves, a branch from base cannot fast-forward → 128
    git::run(&dir, &["branch", "diverged", &base]).unwrap();
    git::run(&dir, &["checkout", "-q", "diverged"]).unwrap();
    write_commit(&dir, "c.txt", "c\n", "diverged");
    git::run(&dir, &["checkout", "-q", "main"]).unwrap();
    let e = git::merge_ff_only(&dir, "diverged").unwrap_err();
    assert_eq!(exit_code(e), 128);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn reset_hard_only_inside_nox_worktrees() {
    let dir = repo("reset");
    let c0 = git::rev_parse(&dir, "HEAD").unwrap();
    let wts = dir.join(".nox").join("worktrees");
    std::fs::create_dir_all(&wts).unwrap();

    // outside `.nox/worktrees` → guarded, repo untouched
    write_commit(&dir, "a.txt", "two\n", "c1");
    let head = git::rev_parse(&dir, "HEAD").unwrap();
    assert!(matches!(
        git::reset_hard(&dir, &c0, &wts),
        Err(GitError::PathGuard(_))
    ));
    assert_eq!(git::rev_parse(&dir, "HEAD").unwrap(), head);

    // inside → allowed
    let wt = wts.join("_integration");
    git::worktree_add(&dir, &wt, "nox/R1/integration", true, &head).unwrap();
    git::reset_hard(&wt, &c0, &wts).unwrap();
    assert_eq!(git::rev_parse(&wt, "HEAD").unwrap(), c0);
    assert_eq!(git::rev_parse(&dir, "HEAD").unwrap(), head);
    std::fs::remove_dir_all(&dir).ok();
}
