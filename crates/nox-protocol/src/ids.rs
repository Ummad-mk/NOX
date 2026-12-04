//! Identifier types (spec 1.8).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Per-project auto-increment run id; displayed `R<run_id>`.
pub type RunId = i64;

/// Task id `T<n>`; split children `T7.1`, `T7.2`, `T7.1.1`.
pub type TaskId = String;

/// Contract id `C<n>`.
pub type ContractId = String;

/// Check id `<task_id>-c<n>`.
pub type CheckId = String;

/// Component id lowercase slug `[a-z][a-z0-9_-]*`.
pub type ComponentId = String;

/// Model id.
pub type ModelId = String;

/// Attempt number starting at 1 per task.
pub type Attempt = u32;

/// Candidate number starting at 1 per attempt (default 1).
pub type Candidate = u32;

/// RFC3339 UTC timestamp with milliseconds.
pub type Timestamp = String;

/// blake3 hex lowercase, 64 chars.
pub type Hash = String;

/// A branch/worktree-safe task id (dots replaced by `_`).
pub fn branch_safe(task: &str) -> String {
    task.replace('.', "_")
}

/// Integration branch `nox/R<run>/integration`.
pub fn integration_branch(run: RunId) -> String {
    format!("nox/R{run}/integration")
}

/// Task attempt branch `nox/R<run>/<task>-a<attempt>[-c<cand>]`.
pub fn attempt_branch(
    run: RunId,
    task: &str,
    attempt: Attempt,
    candidate: Option<Candidate>,
) -> String {
    let base = format!("nox/R{run}/{}-a{attempt}", branch_safe(task));
    match candidate {
        Some(c) if c != 1 => format!("{base}-c{c}"),
        _ => base,
    }
}

/// Newtype wrapper for a validated id (unused placeholder-free; reserved).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct Slug(pub String);
