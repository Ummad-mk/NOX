//! Attempt pipeline: worktree from base, commit step, diff + write-jail, discard, rebase --onto,
//! and concurrent worktree creation under the git mutex.

use nox_exec::attempt::{self, NOX_AUTHOR};
use nox_exec::git;
use std::path::{Path, PathBuf};

const AUTHOR: &str = "User <user@localhost>";

fn repo(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nox-att-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dir = std::fs::canonicalize(&dir).unwrap();
    git::init(&dir, "main").unwrap();
    // the asserts read checked-out files byte for byte: a global core.autocrlf would turn them CRLF
    let st = std::process::Command::new("git")
        .args(["config", "core.autocrlf", "false"])
        .current_dir(&dir)
        .status()
        .unwrap();
    assert!(st.success());
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/a.py"), "a = 1\n").unwrap();
    std::fs::write(dir.join("src/b.py"), "b = 1\n").unwrap();
    std::fs::write(dir.join(".gitignore"), ".nox/\n").unwrap();
    git::commit_all(&dir, "c0", Some(AUTHOR)).unwrap();
    dir
}

fn head(dir: &Path) -> String {
    git::rev_parse(dir, "HEAD").unwrap()
}

#[test]
fn worktree_commit_diff_and_discard() {
    let root = repo("basic");
    let base = head(&root);
    let wt = attempt::create_worktree(&root, 1, "T1", 1, &base).unwrap();
    assert_eq!(wt.branch, "nox/R1/T1-a1");
    assert_eq!(wt.path, root.join(".nox/worktrees/T1-a1"));
    assert_eq!(head(&wt.path), base);

    // no changes → None (spec: "no changes produced" failure)
    assert_eq!(attempt::commit_attempt(&wt.path, "T1", 1).unwrap(), None);

    std::fs::write(wt.path.join("src/a.py"), "a = 2\nprint(a)\n").unwrap();
    std::fs::write(wt.path.join("src/new.py"), "n = 1\n").unwrap();
    std::fs::remove_file(wt.path.join("src/b.py")).unwrap();
    let c = attempt::commit_attempt(&wt.path, "T1", 1).unwrap().unwrap();
    assert_eq!(
        git::run(&wt.path, &["log", "-1", "--format=%an <%ae>|%s"])
            .unwrap()
            .stdout
            .trim(),
        format!("{NOX_AUTHOR}|nox: T1 attempt 1")
    );
    assert_eq!(head(&wt.path), c);

    let d = attempt::compute_diff(&wt.path, &base).unwrap();
    let mut files = d.files_changed.clone();
    files.sort();
    assert_eq!(files, vec!["src/a.py", "src/b.py", "src/new.py"]);
    assert!(d.changes.contains(&('D', "src/b.py".into())));
    assert_eq!(d.lines_added, 3);
    assert_eq!(d.lines_removed, 2);

    assert!(attempt::write_jail(&d, &["src/**".into()]).is_empty());
    let bad = attempt::write_jail(&d, &["src/a.py".into(), "src/new.py".into()]);
    assert_eq!(bad, vec!["src/b.py"]);
    assert!(attempt::write_jail(&d, &["src/".into()]).is_empty());

    // user's branch untouched
    assert_eq!(head(&root), base);
    assert!(git::status_porcelain(&root).unwrap().trim().is_empty());

    attempt::discard_worktree(&root, &wt.path, Some(&wt.branch));
    assert!(!wt.path.exists());
    assert!(!git::branch_exists(&root, &wt.branch));
    assert!(attempt::leftover_worktrees(&root).is_empty());
    assert!(attempt::leftover_branches(&root, 1).is_empty());
}

#[test]
fn rename_out_of_jail_and_symlinks_are_violations() {
    let root = repo("jail");
    let base = head(&root);
    let wt = attempt::create_worktree(&root, 1, "T2", 1, &base).unwrap();
    std::fs::create_dir_all(wt.path.join("lib")).unwrap();
    git::run(&wt.path, &["mv", "src/a.py", "lib/a.py"]).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("/etc/passwd", wt.path.join("src/link")).unwrap();
    attempt::commit_attempt(&wt.path, "T2", 1).unwrap().unwrap();
    let d = attempt::compute_diff(&wt.path, &base).unwrap();
    let bad = attempt::write_jail(&d, &["src/**".into()]);
    assert!(bad.contains(&"lib/a.py".to_string()), "{bad:?}");
    #[cfg(unix)]
    {
        assert_eq!(d.symlinks, vec!["src/link"]);
        assert!(bad.contains(&"src/link".to_string()));
    }
}

#[test]
fn non_ascii_paths_are_not_quoted() {
    let root = repo("utf8");
    let base = head(&root);
    let wt = attempt::create_worktree(&root, 1, "T1", 1, &base).unwrap();
    std::fs::write(wt.path.join("src/fran\u{e7}ais.py"), "x = 1\n").unwrap();
    attempt::commit_attempt(&wt.path, "T1", 1).unwrap().unwrap();
    let d = attempt::compute_diff(&wt.path, &base).unwrap();
    assert_eq!(d.files_changed, vec!["src/fran\u{e7}ais.py"]);
    assert!(attempt::write_jail(&d, &["src/**".into()]).is_empty());
}

#[test]
fn create_worktree_is_idempotent_after_crash() {
    let root = repo("idem");
    let base = head(&root);
    let wt = attempt::create_worktree(&root, 1, "T1.2", 3, &base).unwrap();
    assert_eq!(wt.branch, "nox/R1/T1_2-a3");
    std::fs::write(wt.path.join("src/a.py"), "half-done\n").unwrap();
    // NOX died mid-attempt; the retry recreates from scratch
    let again = attempt::create_worktree(&root, 1, "T1.2", 3, &base).unwrap();
    assert_eq!(
        std::fs::read_to_string(again.path.join("src/a.py")).unwrap(),
        "a = 1\n"
    );
}

#[test]
fn rebase_onto_replays_only_the_tasks_own_commits() {
    let root = repo("onto");
    let h0 = head(&root);
    // integration: H0 → H1 (task X) ; task Y starts at H1, writes b.py
    std::fs::write(root.join("src/a.py"), "a = 'x'\n").unwrap();
    let h1 = git::commit_all(&root, "X", Some(AUTHOR)).unwrap();
    let y = attempt::create_worktree(&root, 1, "Y", 1, &h1).unwrap();
    std::fs::write(y.path.join("src/b.py"), "b = 'y'\n").unwrap();
    attempt::commit_attempt(&y.path, "Y", 1).unwrap().unwrap();
    // integration reset to H0 (X was the culprit): Y must not bring X back
    let out = git::rebase_onto(&y.path, &h0, &h1);
    assert!(out.ok(), "{out:?}");
    let files = git::diff_name_only(&y.path, &h0, "HEAD").unwrap();
    assert_eq!(files, vec!["src/b.py"]);
    assert_eq!(
        std::fs::read_to_string(y.path.join("src/a.py")).unwrap(),
        "a = 1\n"
    );
    assert!(git::is_ancestor(&root, &h0, &head(&y.path)).unwrap());
}

#[test]
fn rebase_conflict_reports_files_and_aborts() {
    let root = repo("conflict");
    let h0 = head(&root);
    let t = attempt::create_worktree(&root, 1, "T", 1, &h0).unwrap();
    std::fs::write(t.path.join("src/a.py"), "a = 'task'\n").unwrap();
    attempt::commit_attempt(&t.path, "T", 1).unwrap().unwrap();
    std::fs::write(root.join("src/a.py"), "a = 'other'\n").unwrap();
    let h1 = git::commit_all(&root, "other", Some(AUTHOR)).unwrap();
    let out = git::rebase_onto(&t.path, &h1, &h0);
    assert_eq!(out.exit_code, 1);
    assert_eq!(git::conflicted_files(&t.path), vec!["src/a.py"]);
    git::rebase_abort(&t.path).unwrap();
    assert!(git::status_porcelain(&t.path).unwrap().trim().is_empty());
}

#[test]
fn concurrent_worktree_creation_under_git_mutex() {
    let root = repo("concurrent");
    let base = head(&root);
    let handles: Vec<_> = (1..=8)
        .map(|i| {
            let root = root.clone();
            let base = base.clone();
            std::thread::spawn(move || {
                let id = format!("T{i}");
                let wt = attempt::create_worktree(&root, 1, &id, 1, &base).unwrap();
                std::fs::write(wt.path.join(format!("src/f{i}.py")), "x\n").unwrap();
                attempt::commit_attempt(&wt.path, &id, 1).unwrap().unwrap();
                attempt::discard_worktree(&root, &wt.path, Some(&wt.branch));
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    assert!(attempt::leftover_worktrees(&root).is_empty());
    assert!(attempt::leftover_branches(&root, 1).is_empty());
}
