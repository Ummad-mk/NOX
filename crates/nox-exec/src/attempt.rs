//! Per-attempt git pipeline (NOX spec Phase 4 per-attempt procedure + 8.4):
//! worktree `nox/R<run>/<task>-a<n>` at `.nox/worktrees/<task>-a<n>` from `base_commit`,
//! commit step (author `NOX <nox@localhost>`), diff against `base_commit`, write-jail, discard.
//! Ref/worktree-metadata mutations hold [`git::git_lock`]; commits inside one worktree do not.

use crate::git::{self, GitError};
use nox_core::globs::glob_match;
use std::path::{Path, PathBuf};

pub const NOX_AUTHOR: &str = "NOX <nox@localhost>";

/// `nox/R<run>/<task>-a<attempt>`; dots in split task ids become `_` (spec 1.8).
pub fn attempt_branch(run_id: i64, task_id: &str, attempt: u32) -> String {
    format!("nox/R{run_id}/{}-a{attempt}", task_id.replace('.', "_"))
}

/// `.nox/worktrees/<task>-a<attempt>`.
pub fn attempt_worktree(root: &Path, task_id: &str, attempt: u32) -> PathBuf {
    root.join(".nox/worktrees")
        .join(format!("{}-a{attempt}", task_id.replace('.', "_")))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttemptWorktree {
    pub path: PathBuf,
    pub branch: String,
    pub base_commit: String,
}

/// Create the attempt worktree on a new branch from `base_commit`. Idempotent after a crash:
/// a leftover worktree/branch of the same name is removed first (its work was never trusted).
pub fn create_worktree(
    root: &Path,
    run_id: i64,
    task_id: &str,
    attempt: u32,
    base_commit: &str,
) -> Result<AttemptWorktree, GitError> {
    let branch = attempt_branch(run_id, task_id, attempt);
    let path = attempt_worktree(root, task_id, attempt);
    let _g = git::git_lock();
    remove_locked(root, &path, Some(&branch));
    git::worktree_add(root, &path, &branch, true, base_commit)?;
    Ok(AttemptWorktree {
        path,
        branch,
        base_commit: base_commit.to_string(),
    })
}

/// Check out an existing branch into a worktree (merge queue after a restart).
pub fn ensure_worktree_for_branch(root: &Path, path: &Path, branch: &str) -> Result<(), GitError> {
    if path.join(".git").exists() {
        return Ok(());
    }
    let _g = git::git_lock();
    let _ = git::worktree_prune(root);
    git::worktree_add(root, path, branch, false, "")?;
    Ok(())
}

/// Commit step: `git add -A && git commit -m "nox: <task> attempt <n>"`. `None` when nothing changed.
pub fn commit_attempt(wt: &Path, task_id: &str, attempt: u32) -> Result<Option<String>, GitError> {
    if git::status_porcelain(wt)?.trim().is_empty() {
        return Ok(None);
    }
    let msg = format!("nox: {task_id} attempt {attempt}");
    git::commit_all(wt, &msg, Some(NOX_AUTHOR)).map(Some)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiffSummary {
    /// `(status, path)`; renames contribute both old and new path
    pub changes: Vec<(char, String)>,
    pub files_changed: Vec<String>,
    pub lines_added: u64,
    pub lines_removed: u64,
    /// paths added or changed as symlinks (mode 120000)
    pub symlinks: Vec<String>,
}

/// Diff `base..HEAD` in the worktree: name-status (rename-aware), numstat, symlink detection.
pub fn compute_diff(wt: &Path, base: &str) -> Result<DiffSummary, GitError> {
    let raw = git::diff_raw(wt, base, "HEAD")?;
    let mut d = DiffSummary::default();
    for c in &raw {
        for p in &c.paths {
            d.changes.push((c.status, p.clone()));
            if !d.files_changed.contains(p) {
                d.files_changed.push(p.clone());
            }
        }
        if c.dst_mode == "120000" {
            if let Some(p) = c.paths.last() {
                d.symlinks.push(p.clone());
            }
        }
    }
    for (a, r, _) in git::diff_numstat(wt, base, "HEAD")? {
        d.lines_added += a;
        d.lines_removed += r;
    }
    Ok(d)
}

/// Write-jail: every changed path (both sides of a rename) must match a `files_write` glob, and
/// no symlinks may be added. Returns the violating paths (empty = clean).
pub fn write_jail(diff: &DiffSummary, allowed_globs: &[String]) -> Vec<String> {
    let mut bad: Vec<String> = diff
        .files_changed
        .iter()
        .filter(|p| !allowed_globs.iter().any(|g| path_allowed(g, p)))
        .cloned()
        .collect();
    for s in &diff.symlinks {
        if !bad.contains(s) {
            bad.push(s.clone());
        }
    }
    bad
}

fn path_allowed(glob: &str, path: &str) -> bool {
    let g = glob.trim_start_matches("./");
    if let Some(dir) = g.strip_suffix('/') {
        return path.starts_with(&format!("{dir}/"));
    }
    glob_match(g, path)
}

/// Remove an attempt worktree (force) and optionally its branch. Missing pieces are not errors.
pub fn discard_worktree(root: &Path, path: &Path, delete_branch: Option<&str>) {
    let _g = git::git_lock();
    remove_locked(root, path, delete_branch);
}

fn remove_locked(root: &Path, path: &Path, branch: Option<&str>) {
    if path.exists() {
        if git::worktree_remove(root, path, true).is_err() {
            let _ = std::fs::remove_dir_all(path);
        }
    }
    let _ = git::worktree_prune(root);
    if let Some(b) = branch {
        if git::branch_exists(root, b) {
            let _ = git::branch_delete(root, b, true);
        }
    }
}

/// Delete branches (retained task branches after a green checkpoint).
pub fn delete_branches(root: &Path, branches: &[String]) {
    let _g = git::git_lock();
    for b in branches {
        if git::branch_exists(root, b) {
            let _ = git::branch_delete(root, b, true);
        }
    }
}

/// `.nox/worktrees/*` entries other than `_integration` (leak check, invariant I10).
pub fn leftover_worktrees(root: &Path) -> Vec<String> {
    let mut out = vec![];
    if let Ok(rd) = std::fs::read_dir(root.join(".nox/worktrees")) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if n != "_integration" {
                out.push(n);
            }
        }
    }
    out.sort();
    out
}

/// Branches under `nox/R<run>/` other than the integration branch.
pub fn leftover_branches(root: &Path, run_id: i64) -> Vec<String> {
    let prefix = format!("refs/heads/nox/R{run_id}/");
    git::run(root, &["for-each-ref", "--format=%(refname)", &prefix])
        .map(|o| {
            o.stdout
                .lines()
                .filter_map(|l| l.strip_prefix("refs/heads/"))
                .filter(|b| !b.ends_with("/integration"))
                .map(|s| s.to_string())
                .collect()
        })
        .unwrap_or_default()
}
