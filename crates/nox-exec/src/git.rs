//! `nox-exec::git` thin wrapper around the `git` CLI (NOX spec Phase 3 + 2.12 + F6 VERIFIED).
//! argv arrays; never shell strings; typed results; never pushes; never touches user's branch/tree;
//! `reset_hard` only inside `.nox/worktrees`; F6 exit codes per docs/FACTS.md.

use nox_protocol::spawn::plain_path;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitOut {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}
impl GitOut {
    pub fn ok(&self) -> bool {
        self.exit_code == 0
    }
}

pub type Result<T> = std::result::Result<T, GitError>;

#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error("git not found / spawn failed: {0}")]
    Spawn(String),
    #[error("git `{cmd}` exited {exit_code}: {stderr}")]
    NonZero {
        cmd: String,
        exit_code: i32,
        stdout: String,
        stderr: String,
    },
    #[error("PATH_GUARD: `{0}` is outside `.nox/worktrees` (reset_hard forbidden)")]
    PathGuard(String),
}

/// Run `git -C <dir> <args...>`. No shell. Returns typed result (does NOT error on nonzero; inspect `exit_code`).
/// `core.quotePath=false` keeps non-ASCII paths as plain UTF-8 instead of quoted octal escapes,
/// so paths from `diff`, `ls-files` and `status` match the task's globs.
pub fn run(dir: &Path, args: &[&str]) -> std::io::Result<GitOut> {
    run_env(dir, args, &[])
}

fn run_env(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> std::io::Result<GitOut> {
    let out = nox_protocol::spawn::output(
        Command::new("git")
            .args(["-c", "core.quotePath=false", "-C"])
            .arg(plain_path(dir))
            .args(args)
            .envs(env.iter().copied()),
    )?;
    Ok(GitOut {
        exit_code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    })
}

fn check(out: GitOut, cmd: &str) -> Result<GitOut> {
    if out.ok() {
        Ok(out)
    } else {
        Err(GitError::NonZero {
            cmd: cmd.into(),
            exit_code: out.exit_code,
            stdout: out.stdout,
            stderr: out.stderr,
        })
    }
}

/// `git worktree add -b <branch> <path> <ref>` OR `git worktree add <path> <branch>`. One branch can't be in two worktrees (F6 -> exit 128).
pub fn worktree_add(
    dir: &Path,
    path: &Path,
    branch: &str,
    new_branch: bool,
    reference: &str,
) -> Result<GitOut> {
    let p = plain_path(path).to_string_lossy().to_string();
    let args: Vec<String> = if new_branch {
        vec![
            "worktree".into(),
            "add".into(),
            "-b".into(),
            branch.into(),
            p,
            reference.into(),
        ]
    } else {
        vec!["worktree".into(), "add".into(), p, branch.into()]
    };
    let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let out = run(dir, &refs).map_err(|e| GitError::Spawn(e.to_string()))?;
    check(out, "worktree add")
}

/// `git worktree add --detach <path> <commit>` (checkpoints/bisect).
pub fn worktree_add_detached(dir: &Path, path: &Path, commit: &str) -> Result<GitOut> {
    let p = plain_path(path).to_string_lossy().to_string();
    let out = run(dir, &["worktree", "add", "--detach", &p, commit])
        .map_err(|e| GitError::Spawn(e.to_string()))?;
    check(out, "worktree add --detach")
}

/// `git worktree remove [--force]`. dirty -> exit 128 unless force.
pub fn worktree_remove(dir: &Path, path: &Path, force: bool) -> Result<GitOut> {
    let p = plain_path(path).to_string_lossy().to_string();
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(&p);
    let out = run(dir, &args).map_err(|e| GitError::Spawn(e.to_string()))?;
    check(out, "worktree remove")
}

pub fn worktree_prune(dir: &Path) -> Result<GitOut> {
    let out = run(dir, &["worktree", "prune"]).map_err(|e| GitError::Spawn(e.to_string()))?;
    check(out, "worktree prune")
}

pub fn worktree_list(dir: &Path) -> Result<String> {
    Ok(check(
        run(dir, &["worktree", "list"]).map_err(|e| GitError::Spawn(e.to_string()))?,
        "worktree list",
    )?
    .stdout)
}

pub fn branch_delete(dir: &Path, branch: &str, force: bool) -> Result<GitOut> {
    let flag = if force { "-D" } else { "-d" };
    let out = run(dir, &["branch", flag, branch]).map_err(|e| GitError::Spawn(e.to_string()))?;
    check(out, "branch delete")
}

/// `git add -A && git commit -m <message>`. `author` = `"Name <email>"`; when given it is used as both
/// author and committer, so commits do not depend on the machine's git identity. No changes → `NonZero`.
pub fn commit_all(dir: &Path, message: &str, author: Option<&str>) -> Result<String> {
    check(
        run(dir, &["add", "-A"]).map_err(|e| GitError::Spawn(e.to_string()))?,
        "add -A",
    )?;
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(plain_path(dir))
        .args(["commit", "-q", "-m", message]);
    if let Some((name, email)) = author.and_then(split_ident) {
        cmd.env("GIT_AUTHOR_NAME", name)
            .env("GIT_AUTHOR_EMAIL", email)
            .env("GIT_COMMITTER_NAME", name)
            .env("GIT_COMMITTER_EMAIL", email);
    }
    let o = nox_protocol::spawn::output(&mut cmd).map_err(|e| GitError::Spawn(e.to_string()))?;
    let out = GitOut {
        exit_code: o.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
    };
    if !out.ok() {
        return Err(GitError::NonZero {
            cmd: "commit".into(),
            exit_code: out.exit_code,
            stdout: out.stdout,
            stderr: out.stderr,
        });
    }
    rev_parse(dir, "HEAD")
}

pub fn rev_parse(dir: &Path, what: &str) -> Result<String> {
    Ok(check(
        run(dir, &["rev-parse", what]).map_err(|e| GitError::Spawn(e.to_string()))?,
        "rev-parse",
    )?
    .stdout
    .trim()
    .to_string())
}

pub fn status_porcelain(dir: &Path) -> Result<String> {
    Ok(check(
        run(dir, &["status", "--porcelain"]).map_err(|e| GitError::Spawn(e.to_string()))?,
        "status",
    )?
    .stdout)
}

/// `git rebase <onto>`. conflict -> exit 1; invalid upstream -> 128. Caller runs `rebase_abort`.
pub fn rebase(dir: &Path, onto: &str) -> GitOut {
    rebase_as_nox(dir, &["rebase", onto])
}

/// A rebase writes new commits. Commit them as NOX (authors are kept), as `commit_all` does, so a
/// merge does not fail with "Committer identity unknown" on a machine with no git identity.
fn rebase_as_nox(dir: &Path, args: &[&str]) -> GitOut {
    let (name, email) = split_ident(crate::attempt::NOX_AUTHOR).unwrap_or(("NOX", "nox@localhost"));
    let env = [("GIT_COMMITTER_NAME", name), ("GIT_COMMITTER_EMAIL", email)];
    run_env(dir, args, &env).unwrap_or(GitOut {
        exit_code: -1,
        stdout: String::new(),
        stderr: "spawn failed".into(),
    })
}

/// `git rebase --onto <onto> <upstream>`: replay only the commits after `upstream` (the task's own
/// commits after its `base_commit`) onto `onto`. Conflict → exit 1. Caller runs `rebase_abort`.
pub fn rebase_onto(dir: &Path, onto: &str, upstream: &str) -> GitOut {
    rebase_as_nox(dir, &["rebase", "--onto", onto, upstream])
}

/// Paths with unmerged entries (during a conflicted rebase).
pub fn conflicted_files(dir: &Path) -> Vec<String> {
    run(dir, &["diff", "--name-only", "--diff-filter=U"])
        .map(|o| {
            o.stdout
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// `git diff --raw -M <from> <to>` parsed as `(status, src_mode, dst_mode, paths)`.
pub fn diff_raw(dir: &Path, from: &str, to: &str) -> Result<Vec<RawChange>> {
    let out = check(
        run(dir, &["diff", "--raw", "-M", "--no-abbrev", from, to])
            .map_err(|e| GitError::Spawn(e.to_string()))?,
        "diff --raw",
    )?;
    Ok(out
        .stdout
        .lines()
        .filter_map(|l| {
            let (meta, paths) = l.split_once('\t')?;
            let f: Vec<&str> = meta.trim_start_matches(':').split_whitespace().collect();
            if f.len() < 5 {
                return None;
            }
            Some(RawChange {
                src_mode: f[0].to_string(),
                dst_mode: f[1].to_string(),
                status: f[4].chars().next().unwrap_or('M'),
                paths: paths.split('\t').map(|s| s.to_string()).collect(),
            })
        })
        .collect())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawChange {
    pub src_mode: String,
    pub dst_mode: String,
    /// A, M, D, R, C, T
    pub status: char,
    /// one path, or `[old, new]` for renames/copies
    pub paths: Vec<String>,
}

pub fn branch_exists(dir: &Path, branch: &str) -> bool {
    run(
        dir,
        &[
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ],
    )
    .map(|o| o.ok())
    .unwrap_or(false)
}

/// Process-wide git mutex (NOX spec 8.4 step 2): anything that mutates refs or `.git/worktrees`
/// metadata — worktree add/remove/prune, branch create/delete, rebase, merges, resets — holds it.
/// Commits inside a single worktree do not.
pub fn git_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|p| p.into_inner())
}

pub fn rebase_abort(dir: &Path) -> Result<GitOut> {
    check(
        run(dir, &["rebase", "--abort"]).map_err(|e| GitError::Spawn(e.to_string()))?,
        "rebase --abort",
    )
}

/// `git merge --ff-only <branch>`. non-ff -> exit 128. real-ff -> 0.
pub fn merge_ff_only(dir: &Path, branch: &str) -> Result<GitOut> {
    check(
        run(dir, &["merge", "--ff-only", branch]).map_err(|e| GitError::Spawn(e.to_string()))?,
        "merge --ff-only",
    )
}

/// `git reset --hard <commit>` — **only inside `.nox/worktrees`** (NOX spec 2.12.8 + 8.7).
pub fn reset_hard(dir: &Path, commit: &str, nox_worktrees_root: &Path) -> Result<GitOut> {
    if !is_under(dir, nox_worktrees_root) {
        return Err(GitError::PathGuard(dir.display().to_string()));
    }
    check(
        run(dir, &["reset", "--hard", commit]).map_err(|e| GitError::Spawn(e.to_string()))?,
        "reset --hard",
    )
}

fn is_under(path: &Path, root: &Path) -> bool {
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let rcanon = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    canon.starts_with(&rcanon)
}

pub fn diff_name_only(dir: &Path, from: &str, to: &str) -> Result<Vec<String>> {
    let out = check(
        run(dir, &["diff", "--name-only", from, to]).map_err(|e| GitError::Spawn(e.to_string()))?,
        "diff --name-only",
    )?;
    Ok(out
        .stdout
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect())
}

pub fn diff_numstat(dir: &Path, from: &str, to: &str) -> Result<Vec<(u64, u64, String)>> {
    let out = check(
        run(dir, &["diff", "--numstat", from, to]).map_err(|e| GitError::Spawn(e.to_string()))?,
        "diff --numstat",
    )?;
    Ok(out
        .stdout
        .lines()
        .filter_map(|l| {
            let mut p = l.split('\t');
            let a = p.next()?.parse().ok()?;
            let r = p.next()?.parse().ok()?;
            let f = p.next()?.to_string();
            Some((a, r, f))
        })
        .collect())
}

pub fn ls_files(dir: &Path) -> Result<Vec<String>> {
    let out = check(
        run(dir, &["ls-files"]).map_err(|e| GitError::Spawn(e.to_string()))?,
        "ls-files",
    )?;
    Ok(out
        .stdout
        .lines()
        .map(|l| l.to_string())
        .filter(|l| !l.is_empty())
        .collect())
}

/// `git merge-base --is-ancestor <a> <b>`. true if a is ancestor of b.
pub fn is_ancestor(dir: &Path, a: &str, b: &str) -> Result<bool> {
    Ok(run(dir, &["merge-base", "--is-ancestor", a, b])
        .map_err(|e| GitError::Spawn(e.to_string()))?
        .ok())
}

/// `git init -b <branch>`.
pub fn init(dir: &Path, branch: &str) -> Result<GitOut> {
    check(
        run(dir, &["init", "-b", branch]).map_err(|e| GitError::Spawn(e.to_string()))?,
        "init",
    )
}

pub fn git_dir(dir: &Path) -> PathBuf {
    dir.join(".git")
}

fn split_ident(ident: &str) -> Option<(&str, &str)> {
    let (name, rest) = ident.split_once('<')?;
    let email = rest.strip_suffix('>')?;
    Some((name.trim(), email.trim()))
}
