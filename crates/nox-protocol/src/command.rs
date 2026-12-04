//! Command catalogue (spec 2.4.1 + Phase 8 `SelectModel`). A request for a side effect; never mutates state directly.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{CheckId, CheckPhase, EditFormat, ModelId, TaskId};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Command {
    CallPlanner {
        request_id: String,
        kind: PlannerKind,
        prompt_artifact: String,
    },
    ValidateArtifact {
        request_id: String,
        schema: String,
        artifact: String,
    },
    ShowForApproval {
        design_artifact: String,
    },
    ProvisionIntegration {
        run_id: i64,
        base_ref: String,
    },
    CommitStubs {
        files: Vec<String>,
    },
    ComputeContext {
        task_id: TaskId,
        attempt: u32,
        level: u8,
        model: ModelId,
    },
    CreateWorktree {
        task_id: TaskId,
        attempt: u32,
        candidate: u32,
        base_commit: String,
    },
    RunAdapter {
        task_id: TaskId,
        attempt: u32,
        candidate: u32,
        executor: String,
        rendered_prompt_artifact: String,
        timeout_s: u64,
    },
    CancelAttempt {
        task_id: TaskId,
        attempt: u32,
        candidate: u32,
        grace_s: u64,
    },
    ComputeDiff {
        task_id: TaskId,
        attempt: u32,
        candidate: u32,
    },
    RunChecks {
        task_id: TaskId,
        attempt: u32,
        candidate: u32,
        check_ids: Vec<CheckId>,
        phase: CheckPhase,
    },
    EnqueueMerge {
        task_id: TaskId,
        attempt: u32,
        candidate: u32,
    },
    RebaseBranch {
        task_id: TaskId,
        attempt: u32,
        candidate: u32,
        onto: String,
    },
    FastForwardIntegration {
        branch: String,
        expected_head: String,
    },
    ResetIntegration {
        to_commit: String,
    },
    DiscardWorktree {
        task_id: TaskId,
        attempt: u32,
        candidate: u32,
        delete_branch: bool,
    },
    RecordLesson {
        signature: String,
        fix_ref: String,
        extra: serde_json::Value,
    },
    LookupLessons {
        task_id: TaskId,
        signature: String,
    },
    SampleResources,
    WriteReport {
        run_id: i64,
    },
    Notify {
        level: String,
        message: String,
    },
    ScheduleWakeup {
        at: String,
        reason: String,
    },
    /// Phase 8: executed by nox-intel router; result is `ModelSelected`.
    SelectModel {
        task_id: TaskId,
        attempt: u32,
        exclude: Vec<ModelId>,
    },
}

/// Planner kind (spec 2.4.1 `kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlannerKind {
    Design,
    Decompose,
    Replan,
    Split,
    Critique,
    Diagnose,
    TestsRepair,
}

/// `edit_format` selection helper re-exported for command users.
pub type EditFormatAlias = EditFormat;
