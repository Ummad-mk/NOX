//! NOX protocol: shared types ONLY (ids, enums, event/command types, JSON schemas, adapter RPC types). No logic.
//!
//! Serialization is serde; schemas are generated with `schemars`. Unknown event kinds
//! deserialize into [`EventPayload::Unknown`] and are skipped by the reducer.

pub mod adapter;
pub mod command;
pub mod design;
pub mod event;
pub mod ids;
pub mod plan;

pub use adapter::*;
pub use command::*;
pub use design::*;
pub use event::*;
pub use ids::*;
pub use plan::*;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Failure classes (exact enum, spec 2.11.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[allow(non_camel_case_types)]
pub enum FailureClass {
    SYNTAX,
    TYPE,
    TEST_ASSERT,
    IMPORT_MISSING,
    EDIT_APPLY_FAILED,
    CONTRACT_MISMATCH,
    CONTEXT_MISSING,
    TASK_TOO_LARGE,
    BOUNDARY_VIOLATION,
    INTEGRATION_FAILURE,
    ENV,
    TIMEOUT,
    OOM,
    INFRA,
    FLAKY,
    UNKNOWN,
}

/// Oracle tier for checks, O1 (cheapest) .. O7 (model review).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum CheckTier {
    O1,
    O2,
    O3,
    O4,
    O5,
    O6,
    O7,
}

/// Check kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckType {
    Command,
    Signature,
    FileExists,
}

/// Check result status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Pass,
    Fail,
    Error,
    Timeout,
    Skipped,
    Flaky,
}

/// Task kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    Implement,
    Test,
    Stub,
    Config,
    Refactor,
    Docs,
}

/// Task status (spec 2.5.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Pending,
    Ready,
    Running,
    Verifying,
    Verified,
    Queued,
    Merging,
    Done,
    Blocked,
    NeedsHuman,
    Superseded,
    Abandoned,
}

/// Run status (spec 2.5.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Created,
    Designing,
    AwaitingDesignApproval,
    Provisioning,
    Decomposing,
    AwaitingPlanApproval,
    Running,
    Paused,
    Finalizing,
    Finished,
    Failed,
    Aborted,
}

/// Attempt status (spec 2.5.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AttemptStatus {
    Created,
    Running,
    Produced,
    Failed,
    Timeout,
    Crashed,
    Cancelled,
    Verifying,
    Passed,
}

/// Merge-queue item status (spec 2.5.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MergeStatus {
    Queued,
    Rebasing,
    Checking,
    Merged,
    Bounced,
}

/// Executor slot status (spec 2.5.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SlotStatus {
    Idle,
    Reserved,
    Busy,
    Faulted,
}

/// Edit format for model output / adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EditFormat {
    WholeFile,
    SearchReplace,
    UnifiedDiff,
}

/// Merge check phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckPhase {
    PreMerge,
    PostRebase,
    Integration,
    Checkpoint,
}
