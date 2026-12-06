//! Event envelope + payload catalogue (spec 2.6). Unknown kinds -> `EventPayload::Unknown`, skipped by reducer.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{CheckPhase, CheckStatus, EditFormat, FailureClass};

/// Event envelope (spec 2.6).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Event {
    pub seq: u64,
    pub v: u32,
    pub run_id: i64,
    pub ts: String,
    pub kind: String,
    #[serde(default)]
    pub task_id: Option<String>,
    #[serde(default)]
    pub attempt: Option<u32>,
    #[serde(default)]
    pub candidate: Option<u32>,
    pub payload: EventPayload,
}

/// An event before it is persisted (no `seq` yet); `Store::append` assigns seqs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NewEvent {
    pub v: u32,
    pub run_id: i64,
    pub ts: String,
    #[serde(default)]
    pub task_id: Option<String>,
    #[serde(default)]
    pub attempt: Option<u32>,
    #[serde(default)]
    pub candidate: Option<u32>,
    pub payload: EventPayload,
}

/// Current event envelope version.
pub const EVENT_VERSION: u32 = 1;

impl NewEvent {
    pub fn new(run_id: i64, ts: impl Into<String>, payload: EventPayload) -> Self {
        Self {
            v: EVENT_VERSION,
            run_id,
            ts: ts.into(),
            task_id: None,
            attempt: None,
            candidate: None,
            payload,
        }
    }

    pub fn with_task(mut self, task_id: impl Into<String>) -> Self {
        self.task_id = Some(task_id.into());
        self
    }

    pub fn with_attempt(mut self, attempt: u32) -> Self {
        self.attempt = Some(attempt);
        self
    }

    pub fn with_candidate(mut self, candidate: u32) -> Self {
        self.candidate = Some(candidate);
        self
    }

    /// Envelope `kind`, derived from the payload's `kind` tag (or `raw.kind`).
    pub fn kind(&self) -> String {
        payload_kind(&self.payload)
    }

    pub fn into_event(self, seq: u64) -> Event {
        Event {
            seq,
            v: self.v,
            run_id: self.run_id,
            ts: self.ts,
            kind: payload_kind(&self.payload),
            task_id: self.task_id,
            attempt: self.attempt,
            candidate: self.candidate,
            payload: self.payload,
        }
    }
}

/// `kind` string of a payload, as stored in the `events.kind` column.
pub fn payload_kind(payload: &EventPayload) -> String {
    if let EventPayload::Unknown { raw } = payload {
        return raw
            .get("kind")
            .and_then(|k| k.as_str())
            .unwrap_or("Unknown")
            .to_string();
    }
    match serde_json::to_value(payload) {
        Ok(v) => v
            .get("kind")
            .and_then(|k| k.as_str())
            .unwrap_or("Unknown")
            .to_string(),
        Err(_) => "Unknown".to_string(),
    }
}

/// Lint issue `{code, severity, task_ids, message}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LintIssue {
    pub code: String,
    pub severity: String,
    #[serde(default)]
    pub task_ids: Vec<String>,
    pub message: String,
}

macro_rules! events {
    ( $( $v:ident { $( $f:ident : $t:ty ),* $(,)? } ),* $(,)? ) => {
        /// Payload enum, `#[serde(tag = "kind")]`; unknown kinds -> [`EventPayload::Unknown`].
        #[derive(Debug, Clone, PartialEq, JsonSchema)]
        #[serde(tag = "kind")]
        pub enum EventPayload {
            $( $v { $( $f : $t ),* }, )*
            /// Unknown/future event kind; `raw` preserves the full payload. Skipped by the reducer.
            Unknown { raw: serde_json::Value },
        }

        /// Serialize/deserialize mirror without the `Unknown` variant.
        #[derive(Serialize, Deserialize)]
        #[serde(tag = "kind")]
        enum KnownPayload { $( $v { $( $f : $t ),* }, )* }

        impl Serialize for EventPayload {
            fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
            where S: serde::Serializer {
                let repr = match self {
                    $( EventPayload::$v { $( $f ),* } => KnownPayload::$v { $( $f: $f.clone() ),* }, )*
                    EventPayload::Unknown { raw } => return raw.serialize(serializer),
                };
                repr.serialize(serializer)
            }
        }

        impl<'de> Deserialize<'de> for EventPayload {
            fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
            where D: serde::Deserializer<'de> {
                let raw = serde_json::Value::deserialize(deserializer)?;
                match KnownPayload::deserialize(raw.clone()) {
                    Ok(k) => Ok(match k {
                        $( KnownPayload::$v { $( $f ),* } => EventPayload::$v { $( $f ),* }, )*
                    }),
                    Err(_) => Ok(EventPayload::Unknown { raw }),
                }
            }
        }
    };
}

events! {
    ProjectInitialized { root_path: String },
    RunCreated { goal: String, config_hash: String },
    DesignRequested { request_id: String, prompt_artifact: String, planner_kind: String },
    DesignReceived { request_id: String, raw_artifact: String, parsed_artifact: Option<String>, lint_errors: Vec<LintIssue> },
    DesignApproved { design_version: u64, note: Option<String> },
    DesignRejected { design_version: u64, note: Option<String> },
    IntegrationProvisioned { branch: String, worktree: String, base_commit: String },
    StubsCommitted { commit: String, files: Vec<String> },
    PlanRequested { request_id: String, prompt_artifact: String, planner_kind: String, lint_errors: Vec<LintIssue> },
    PlanReceived { request_id: String, raw_artifact: String, parsed_artifact: Option<String>, lint_errors: Vec<LintIssue> },
    PlanAccepted { plan_artifact: String, task_count: u64, group_count: u64 },
    TaskCreated { card_artifact: String, parent: Option<String> },
    TaskReady { reason: String },
    TaskBlocked { reason: String },
    TaskUnblocked { reason: String },
    ModelSelected { model_id: String, level: u8, edit_format: EditFormat, candidates_k: u32, reasons: Vec<String>, rng_seed: u64 },
    LessonsFetched { lesson_ids: Vec<i64> },
    ContextBuilt { prompt_artifact: String, est_tokens: u64, included_files: Vec<String>, dropped_sections: Vec<String> },
    TaskDispatched { executor_id: String, resources_granted: serde_json::Value, base_commit: String },
    WorktreeCreated { path: String, branch: String, base_commit: String },
    AttemptStarted { model_id: String, level: u8, prompt_hash: String },
    AdapterProgress { message: String },
    AttemptFinished { status: String, summary: Option<String>, output_artifact: Option<String> },
    DiffComputed { diff_artifact: String, files_changed: Vec<String>, lines_added: u64, lines_removed: u64 },
    BoundaryViolation { paths: Vec<String> },
    CheckStarted { check_id: String, phase: CheckPhase },
    CheckFinished { check_id: String, phase: CheckPhase, status: CheckStatus, duration_ms: u64, output_artifact: Option<String>, normalized_error_sig: Option<String> },
    ChecksFinished { phase: CheckPhase, all_passed: bool, failed_check_ids: Vec<String>, skipped_check_ids: Vec<String> },
    FailureClassified { class: FailureClass, signature: String, evidence_excerpt: String },
    LadderAdvanced { from_rung: String, to_rung: String, change: serde_json::Value },
    TaskSplit { children: Vec<String>, plan_patch_artifact: String },
    ReplanRequested { failure_report_artifact: String, frozen_task_ids: Vec<String> },
    ReplanApplied { failure_report_artifact: String, frozen_task_ids: Vec<String> },
    MergeQueued { queue_position: u64 },
    MergeStarted { integration_head: String },
    RebaseResult { ok: bool, conflicting_files: Vec<String> },
    MergeSucceeded { new_head: String, old_head: String },
    MergeFailed { reason: String, details_artifact: Option<String> },
    CheckpointPassed { commit: String, merged_task_ids: Vec<String> },
    CheckpointFailed { commit: String, failed_check_ids: Vec<String> },
    BisectStep { commit: String, verdict: String },
    BisectResult { culprit_task_id: String, culprit_commit: String },
    IntegrationReset { to_commit: String, invalidated_task_ids: Vec<String>, requeued_task_ids: Vec<String> },
    ResourceSample { free_ram_mb: u64, cpu_load_pct: Option<f64>, endpoints: serde_json::Value },
    BackoffScheduled { target: String, delay_ms: u64, reason: String },
    ModelCircuitOpened { model_id: String },
    ModelCircuitClosed { model_id: String },
    LessonRecorded { lesson_id: i64, signature: String },
    RunPaused { reason: String },
    RunResumed { reason: String },
    RunAborted { reason: String },
    RunFinished { reason: String },
    InvariantViolation { machine: String, from: String, event: String, detail: String },
    IntegrationDiverged { expected: String, actual: String },
    UserCommand { name: String, args: serde_json::Value },
    // Phase 7
    RedValidated { task_id: String, outcome: String, check_id: String, excerpt: String },
    CandidateScored { task_id: String, attempt: u32, candidate: u32, passed_checks: u64, failed_checks: u64, diff_lines: u64, selected: bool },
    LessonUsed { task_id: String, attempt: u32, lesson_id: i64 },
    CritiqueReceived { request_id: String, issues: serde_json::Value, patch_artifact: Option<String> },
    LevelAdapted { model_id: String, task_kind: String, from: u8, to: u8, reason: String },
    // Phase 8
    EdgeAdded { task_id: String, other_id: String, edge_kind: String, reason: String },
    ConflictDetected { task_id: String, files: Vec<String>, with_task_ids: Vec<String> },
    LockAcquired { task_id: String, locks: Vec<String> },
    LockReleased { task_id: String, locks: Vec<String> },
    GrantIssued { task_id: String, resources: serde_json::Value },
    GrantReleased { task_id: String },
}
