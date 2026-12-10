//! Provisioning (NOX spec Phase 3 req5): integration branch + worktree + stubs/tests + scaffold conflict.
//! `nox/R<run>/integration`; `.nox/worktrees/_integration`; commit `nox: scaffold stubs and tests`.
//! No overwriting; `SCAFFOLD_CONFLICT`; user's branch + working tree untouched; idempotent re-entry.
//!
//! Two steps so the runtime can record a durable event between them:
//! [`provision_branch`] → `IntegrationProvisioned`, then [`commit_scaffold`] → `StubsCommitted`.
//! Each step checks for existing branch/worktree/commit first, so re-running after a crash never duplicates.

use crate::git::{self, GitError};
use nox_protocol::Design;
use std::path::{Path, PathBuf};

pub const SCAFFOLD_COMMIT_MESSAGE: &str = "nox: scaffold stubs and tests";
pub const NOX_AUTHOR: &str = "NOX <nox@localhost>";

#[derive(Debug, thiserror::Error)]
pub enum ProvisionError {
    #[error(transparent)]
    Git(#[from] GitError),
    #[error("SCAFFOLD_CONFLICT: paths already exist with different content: {0:?}")]
    ScaffoldConflict(Vec<String>),
    #[error("NOT_GIT_REPO")]
    NotGitRepo,
    #[error("IO: {0}")]
    Io(#[from] std::io::Error),
}

impl ProvisionError {
    pub fn code(&self) -> &'static str {
        match self {
            ProvisionError::Git(_) => "GIT_ERROR",
            ProvisionError::ScaffoldConflict(_) => "SCAFFOLD_CONFLICT",
            ProvisionError::NotGitRepo => "NOT_GIT_REPO",
            ProvisionError::Io(_) => "IO",
        }
    }
}

/// Result of [`provision_branch`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IntegrationBranch {
    pub branch: String,
    pub worktree: PathBuf,
    pub base_commit: String,
}

/// Result of [`commit_scaffold`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScaffoldCommit {
    pub commit: String,
    pub files: Vec<String>,
}

pub struct Provisioned {
    pub branch: String,
    pub worktree: PathBuf,
    pub base_commit: String,
    pub commit: String,
    pub files: Vec<String>,
}

pub fn integration_branch_name(run_id: i64) -> String {
    format!("nox/R{run_id}/integration")
}

pub fn integration_worktree_path(project_root: &Path) -> PathBuf {
    project_root
        .join(".nox")
        .join("worktrees")
        .join("_integration")
}

/// Files the scaffold writes, in order: stubs, test files, then `docs/CONVENTIONS.md` only if `layout` lists it.
pub fn scaffold_files(design: &Design) -> Vec<(String, String)> {
    let mut planned: Vec<(String, String)> = Vec::new();
    for s in &design.stubs {
        planned.push((s.path.clone(), s.content.clone()));
    }
    for t in &design.test_files {
        planned.push((t.path.clone(), t.content.clone()));
    }
    if design.layout.iter().any(|p| p == "docs/CONVENTIONS.md") {
        planned.push(("docs/CONVENTIONS.md".into(), render_conventions(design)));
    }
    planned
}

/// Paths that already exist (in the user's project or at the integration base) with different content.
/// Line endings do not count: with `core.autocrlf=true` a checkout holds CRLF copies of LF blobs.
pub fn scaffold_conflicts(
    project_root: &Path,
    worktree: Option<&Path>,
    design: &Design,
) -> Vec<String> {
    let mut conflicts = Vec::new();
    for (rel, content) in scaffold_files(design) {
        let mut candidates = vec![project_root.join(&rel)];
        if let Some(wt) = worktree {
            candidates.push(wt.join(&rel));
        }
        let differs = candidates.iter().any(|p| {
            p.exists()
                && std::fs::read_to_string(p)
                    .map(|c| c.replace("\r\n", "\n") != content.replace("\r\n", "\n"))
                    .unwrap_or(true)
        });
        if differs {
            conflicts.push(rel);
        }
    }
    conflicts
}

/// Step 1: branch `nox/R<run>/integration` at `base_ref` + worktree `.nox/worktrees/_integration`.
/// Reuses an existing branch/worktree (resumable). Never touches the user's branch or working tree.
pub fn provision_branch(
    project_root: &Path,
    run_id: i64,
    base_ref: &str,
) -> Result<IntegrationBranch, ProvisionError> {
    let inside = git::run(project_root, &["rev-parse", "--is-inside-work-tree"])
        .map(|o| o.ok())
        .unwrap_or(false);
    if !inside {
        return Err(ProvisionError::NotGitRepo);
    }
    let branch = integration_branch_name(run_id);
    let worktree = integration_worktree_path(project_root);
    std::fs::create_dir_all(worktree.parent().expect("worktree has parent"))?;

    let branch_ref = format!("refs/heads/{branch}");
    let branch_exists = git::run(
        project_root,
        &["rev-parse", "--verify", "--quiet", &branch_ref],
    )
    .map(|o| o.ok())
    .unwrap_or(false);
    let base_commit = if branch_exists {
        let subject = git::run(project_root, &["log", "-1", "--format=%s", &branch_ref])
            .map(|o| o.stdout.trim().to_string())
            .unwrap_or_default();
        if subject == SCAFFOLD_COMMIT_MESSAGE {
            git::rev_parse(project_root, &format!("{branch_ref}^"))?
        } else {
            git::rev_parse(project_root, &branch_ref)?
        }
    } else {
        git::rev_parse(project_root, base_ref)?
    };

    ensure_integration_checkout(project_root, &worktree, &branch, Some(&base_commit))?;
    Ok(IntegrationBranch {
        branch,
        worktree,
        base_commit,
    })
}

/// Step 2: write `design.stubs` + `design.test_files` (+ conventions) into the integration worktree and
/// commit `nox: scaffold stubs and tests`. If that commit already exists at the worktree HEAD, returns it.
pub fn commit_scaffold(
    project_root: &Path,
    worktree: &Path,
    design: &Design,
) -> Result<ScaffoldCommit, ProvisionError> {
    let planned = scaffold_files(design);
    // design::validate rejects these too; this write is the last line of defense
    if let Some((bad, _)) = planned
        .iter()
        .find(|(p, _)| !nox_core::design::inside_project(p))
    {
        return Err(ProvisionError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("scaffold path `{bad}` leaves the worktree"),
        )));
    }
    let files: Vec<String> = planned.iter().map(|(p, _)| p.clone()).collect();

    let head_subject = git::run(worktree, &["log", "-1", "--format=%s"])
        .map(|o| o.stdout.trim().to_string())
        .unwrap_or_default();
    if head_subject == SCAFFOLD_COMMIT_MESSAGE {
        return Ok(ScaffoldCommit {
            commit: git::rev_parse(worktree, "HEAD")?,
            files,
        });
    }

    let conflicts = scaffold_conflicts(project_root, Some(worktree), design);
    if !conflicts.is_empty() {
        return Err(ProvisionError::ScaffoldConflict(conflicts));
    }
    for (rel, content) in &planned {
        let dest = worktree.join(rel);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = dest.with_extension(format!("tmp-{}", std::process::id()));
        std::fs::write(&tmp, content)?;
        std::fs::rename(&tmp, &dest).or_else(|_| {
            std::fs::remove_file(&dest).ok();
            std::fs::rename(&tmp, &dest)
        })?;
    }
    // every file was already there with this content: nothing to commit, the base is the scaffold.
    // Ask the index, not `status`: with core.autocrlf=true an LF rewrite of a CRLF checkout shows
    // as modified until it is staged.
    let staged = |args: &[&str]| git::run(worktree, args).is_ok_and(|o| o.ok());
    if staged(&["add", "-A"]) && staged(&["diff", "--cached", "--quiet"]) {
        return Ok(ScaffoldCommit {
            commit: git::rev_parse(worktree, "HEAD")?,
            files,
        });
    }
    let commit = git::commit_all(worktree, SCAFFOLD_COMMIT_MESSAGE, Some(NOX_AUTHOR))?;
    Ok(ScaffoldCommit { commit, files })
}

/// Both steps in one call (used where no event needs to be recorded in between).
/// Put the shared integration worktree on `branch` (every run has its own integration branch, so
/// a later run, or resuming an earlier one, must switch it). A missing branch is created at
/// `create_at`. The worktree only ever holds NOX commits, so switching discards nothing.
pub fn ensure_integration_checkout(
    project_root: &Path,
    worktree: &Path,
    branch: &str,
    create_at: Option<&str>,
) -> Result<(), ProvisionError> {
    let exists = git::branch_exists(project_root, branch);
    if !worktree.join(".git").exists() {
        // stale registration (directory deleted) must not block re-adding
        git::worktree_prune(project_root)?;
        match create_at {
            Some(base) if !exists => git::worktree_add(project_root, worktree, branch, true, base)?,
            _ => git::worktree_add(project_root, worktree, branch, false, "")?,
        };
        return Ok(());
    }
    let current = git::run(worktree, &["symbolic-ref", "--short", "-q", "HEAD"])?;
    if current.stdout.trim() == branch {
        return Ok(());
    }
    let out = match create_at {
        Some(base) if !exists => git::run(worktree, &["checkout", "-q", "-f", "-b", branch, base])?,
        _ => git::run(worktree, &["checkout", "-q", "-f", branch])?,
    };
    if !out.ok() {
        return Err(ProvisionError::Git(git::GitError::NonZero {
            cmd: format!("git checkout {branch}"),
            exit_code: out.exit_code,
            stdout: out.stdout,
            stderr: out.stderr,
        }));
    }
    Ok(())
}

pub fn provision_integration(
    project_root: &Path,
    run_id: i64,
    base_ref: &str,
    design: &Design,
) -> Result<Provisioned, ProvisionError> {
    let conflicts = scaffold_conflicts(project_root, None, design);
    if !conflicts.is_empty() {
        return Err(ProvisionError::ScaffoldConflict(conflicts));
    }
    let b = provision_branch(project_root, run_id, base_ref)?;
    let c = commit_scaffold(project_root, &b.worktree, design)?;
    Ok(Provisioned {
        branch: b.branch,
        worktree: b.worktree,
        base_commit: b.base_commit,
        commit: c.commit,
        files: c.files,
    })
}

fn render_conventions(d: &Design) -> String {
    format!(
        "# Conventions\n\nnaming: {}\nerrors: {}\ndates: {}\nlogging: {}\nimports: {}\n\n{}\n",
        d.conventions.naming,
        d.conventions.errors,
        d.conventions.dates,
        d.conventions.logging,
        d.conventions.imports,
        d.conventions.other.join("\n")
    )
}
