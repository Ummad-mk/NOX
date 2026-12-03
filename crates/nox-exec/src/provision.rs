//! Provisioning (NOX spec Phase 3 req5): integration branch + worktree + stubs/tests + scaffold conflict.
//! `nox/R<run>/integration`; `.nox/worktrees/_integration`; commit `nox: scaffold stubs and tests`.
//! No overwriting; `SCAFFOLD_CONFLICT`; user's branch + working tree untouched; idempotent re-entry.

use crate::git::{self, GitError};
use nox_protocol::Design;
use std::path::{Path, PathBuf};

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

pub struct Provisioned {
    pub branch: String,
    pub worktree: PathBuf,
    pub base_commit: String,
    pub commit: String,
    pub files: Vec<String>,
}

pub fn provision_integration(
    project_root: &Path,
    run_id: i64,
    base_ref: &str,
    design: &Design,
) -> Result<Provisioned, ProvisionError> {
    // project is a git repo; user's current branch/working tree not required clean; never touched
    git::run(project_root, &["rev-parse", "--is-inside-work-tree"])
        .map_err(|_| ProvisionError::NotGitRepo)?;
    let base_commit = git::rev_parse(project_root, base_ref)?;

    let branch = format!("nox/R{run_id}/integration");
    let worktree = project_root
        .join(".nox")
        .join("worktrees")
        .join("_integration");
    let nox_worktrees = project_root.join(".nox").join("worktrees");
    std::fs::create_dir_all(&nox_worktrees)?;

    // scaffold conflict check (no overwriting): files to write that already exist w/ different content
    let mut conflicts = Vec::new();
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
    for (rel, content) in &planned {
        let existing_in_project = project_root.join(rel);
        let existing_in_wt = worktree.join(rel);
        for p in [existing_in_project, existing_in_wt] {
            if p.exists() {
                let cur = std::fs::read_to_string(&p).unwrap_or_default();
                if cur != *content {
                    conflicts.push(rel.clone());
                }
            }
        }
    }
    if !conflicts.is_empty() {
        return Err(ProvisionError::ScaffoldConflict(conflicts));
    }

    // idempotent: check existing branch/worktree before creating
    let branch_exists = git::run(project_root, &["rev-parse", "--verify", &branch])
        .map(|o| o.ok())
        .unwrap_or(false);
    if worktree.exists() && branch_exists {
        // resumable re-entry: reuse; still ensure scaffold + commit
    } else if !worktree.exists() {
        if branch_exists {
            git::worktree_add(project_root, &worktree, &branch, false, "")?;
        } else {
            git::worktree_add(project_root, &worktree, &branch, true, &base_commit)?;
        }
    }

    // write scaffold files
    let mut files = Vec::new();
    for (rel, content) in &planned {
        let dest = worktree.join(rel);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        // nox-store atomic write would go here; write + rename
        let tmp = dest.with_extension(format!("tmp-{}", std::process::id()));
        std::fs::write(&tmp, content)?;
        std::fs::rename(&tmp, &dest).or_else(|_| {
            std::fs::remove_file(&dest).ok();
            std::fs::rename(&tmp, &dest)
        })?;
        files.push(rel.clone());
    }

    // commit `nox: scaffold stubs and tests`
    let commit = match git::commit_all(
        &worktree,
        "nox: scaffold stubs and tests",
        Some("NOX <nox@localhost>"),
    ) {
        Ok(c) => c,
        Err(GitError::NonZero { .. }) => git::rev_parse(&worktree, "HEAD")?, // nothing to commit; already scaffolded
        Err(e) => return Err(e.into()),
    };

    let _ = nox_worktrees;
    Ok(Provisioned {
        branch,
        worktree,
        base_commit,
        commit,
        files,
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
