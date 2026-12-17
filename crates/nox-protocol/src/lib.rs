//! nox-protocol: shared types ONLY (ids, enums, event/command types, JSON schemas, adapter RPC).
//! No logic. See NOX spec Sections 2.1-2.6, 2.9, 2.10, 2.11.1.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub mod ids {
    //! Newtype-free aliases; see NOX spec Section 1.8 (IDs).
    pub type RunId = i64;
    pub type TaskId = String; // "T<n>" or "T7.1" / "T7.1.1"; split dots -> `_` in branches
    pub type Attempt = u32; // starts at 1 per task
    pub type Candidate = u32; // starts at 1 per attempt; default 1
    pub type ContractId = String; // "C<n>"
    pub type CheckId = String; // "<task_id>-c<n>"
    pub type ComponentId = String; // lowercase slug [a-z][a-z0-9_-]*
    pub type CommandId = String;
    pub type RequestId = String;
    pub type ModelId = String;
    pub type ExecutorId = String;
    pub type LockName = String; // e.g. file:Cargo.toml | port:8000 | db:main
    pub type Timestamp = String; // RFC 3339 UTC, milliseconds
    pub type Hash = String; // blake3 hex lowercase, 64 chars; short=first 12 (display only)
}

/// RFC 3339 UTC timestamp with milliseconds (e.g. `2026-12-03T14:05:09.123Z`).
pub type Timestamp = String;
pub const EVENT_VERSION: u32 = 1;

// ---------------------------------------------------------------- enums

/// Task statuses (NOX spec 2.5.2). Terminal: done, superseded, abandoned.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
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

impl TaskStatus {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Done | Self::Superseded | Self::Abandoned)
    }
}

/// Run statuses (NOX spec 2.5.1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    #[default]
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

/// Task kinds (NOX spec 2.3.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    Implement,
    Test,
    Stub,
    Config,
    Refactor,
    Docs,
}

/// Attempt status (NOX spec 2.5.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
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
    // `Failed` reused for verification-failed; see events.
}

/// Merge queue item status (NOX spec 2.5.4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MergeQueueStatus {
    #[default]
    Queued,
    Rebasing,
    Checking,
    Merged,
    Bounced,
}

/// `bounced` reason (NOX spec 2.5.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MergeBouncedReason {
    Conflict,
    PostRebaseCheckFailed,
    HeadMovedRetry,
}

/// `MergeFailed` reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MergeFailureReason {
    Conflict,
    PostRebaseCheckFailed,
    Checks,
}

/// Failure classes (NOX spec 2.11.1, exact).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum FailureClass {
    #[serde(rename = "SYNTAX")]
    Syntax,
    #[serde(rename = "TYPE")]
    Type,
    #[serde(rename = "TEST_ASSERT")]
    TestAssert,
    #[serde(rename = "IMPORT_MISSING")]
    ImportMissing,
    #[serde(rename = "EDIT_APPLY_FAILED")]
    EditApplyFailed,
    #[serde(rename = "CONTRACT_MISMATCH")]
    ContractMismatch,
    #[serde(rename = "CONTEXT_MISSING")]
    ContextMissing,
    #[serde(rename = "TASK_TOO_LARGE")]
    TaskTooLarge,
    #[serde(rename = "BOUNDARY_VIOLATION")]
    BoundaryViolation,
    #[serde(rename = "INTEGRATION_FAILURE")]
    IntegrationFailure,
    #[serde(rename = "ENV")]
    Env,
    #[serde(rename = "TIMEOUT")]
    Timeout,
    #[serde(rename = "OOM")]
    Oom,
    #[serde(rename = "INFRA")]
    Infra,
    #[serde(rename = "FLAKY")]
    Flaky,
    #[serde(rename = "UNKNOWN")]
    Unknown,
}

/// Oracle tiers (NOX spec 2.3.3). Order ascending O1..O7.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
pub enum OracleTier {
    O1,
    O2,
    O3,
    O4,
    O5,
    O6,
    O7,
}

/// Check type (NOX spec 2.3.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckType {
    Command,
    Signature,
    FileExists,
}

/// Check result status (NOX spec 2.3.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Pass,
    Fail,
    Error,
    Timeout,
    Skipped,
    Flaky,
}

/// Verification phase (NOX spec 2.4.1 `RunChecks.phase`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckPhase {
    PreMerge,
    PostRebase,
    Integration,
    Checkpoint,
}

/// Edit format (NOX spec 2.8/2.10).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EditFormat {
    #[default]
    WholeFile,
    SearchReplace,
    UnifiedDiff,
}

/// Planner kind (NOX spec 2.4.1 `CallPlanner.kind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlannerKind {
    Design,
    Decompose,
    Replan,
    Split,
    Critique,
    Diagnose,
    /// Phase 7.
    TestsRepair,
}

// ---------------------------------------------------------------- checks

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Expect {
    pub exit_code: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdout_regex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stderr_regex_absent: Option<String>,
}

/// A machine-run check (NOX spec 2.3.3). Untagged union by `type`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Check {
    Command {
        id: ids::CheckId,
        tier: OracleTier,
        argv: Vec<String>, // argv array only; never a shell string; argv[0] in allowed_programs
        cwd: String,       // relative to worktree root; must not escape
        timeout_s: u64,
        expect: Expect,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        env: Option<std::collections::BTreeMap<String, String>>,
    },
    Signature {
        id: ids::CheckId,
        tier: OracleTier,
        contract: ids::ContractId,
    },
    FileExists {
        id: ids::CheckId,
        tier: OracleTier,
        path: String,
    },
}

impl Check {
    pub fn id(&self) -> &str {
        match self {
            Check::Command { id, .. }
            | Check::Signature { id, .. }
            | Check::FileExists { id, .. } => id,
        }
    }
    pub fn tier(&self) -> OracleTier {
        match self {
            Check::Command { tier, .. }
            | Check::Signature { tier, .. }
            | Check::FileExists { tier, .. } => *tier,
        }
    }
    pub fn kind(&self) -> CheckType {
        match self {
            Check::Command { .. } => CheckType::Command,
            Check::Signature { .. } => CheckType::Signature,
            Check::FileExists { .. } => CheckType::FileExists,
        }
    }
}

// ---------------------------------------------------------------- design

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Tech {
    pub language: TechLanguage,
    pub framework: Option<String>,
    pub database: Option<String>,
    pub libraries: Vec<String>,
    pub package_manager: PackageManager,
    pub test_runner: Vec<String>,
    pub lint_commands: Vec<Vec<String>>,
    pub typecheck_commands: Vec<Vec<String>>,
    pub build_commands: Vec<Vec<String>>,
    /// may be null; if present exactly one `{files}` element; argv[0] allowed
    pub impacted_test_argv: Option<Vec<String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum TechLanguage {
    Python,
    Rust,
    Typescript,
    Javascript,
    Java,
    Cpp,
    Go,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PackageManager {
    Pip,
    Poetry,
    Cargo,
    Npm,
    Pnpm,
    Yarn,
    Maven,
    Gradle,
    None,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Component {
    pub id: ids::ComponentId,
    pub responsibility: String, // <= 200 chars
    pub paths: Vec<String>,
    pub depends_on: Vec<ids::ComponentId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Stub {
    pub path: String,
    pub content: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TestFile {
    pub path: String,
    pub content: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ContractKind {
    Function,
    Class,
    Api,
    DataModel,
    Cli,
    Config,
    Event,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Contract {
    pub id: ids::ContractId,
    pub kind: ContractKind,
    pub owner: ids::ComponentId,
    pub name: String,
    pub file: String,
    pub signature: String,
    pub behavior: String, // precise, <= 400 chars
    pub errors: Vec<String>,
    pub request: Option<serde_json::Value>,
    pub response: Option<serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Conventions {
    pub naming: String, // non-empty
    pub errors: String,
    pub dates: String,
    pub logging: String,
    pub imports: String,
    pub other: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Acceptance {
    pub id: String,
    pub description: String,
    pub argv: Vec<String>, // argv[0] in checks.allowed_programs
    pub timeout_s: u64,
}

/// Approved structured architecture (NOX spec 2.2).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Design {
    pub design_version: u32,
    pub summary: String, // <= 600 chars
    pub constraints: Vec<String>,
    pub tech: Tech,
    pub components: Vec<Component>,
    pub layout: Vec<String>,
    pub stubs: Vec<Stub>,
    pub test_files: Vec<TestFile>,
    pub contracts: Vec<Contract>,
    pub conventions: Conventions,
    pub acceptance: Vec<Acceptance>,
    pub risks: Vec<String>,
}

// ---------------------------------------------------------------- plan

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TaskCard {
    pub id: ids::TaskId,
    pub title: String,
    pub kind: TaskKind,
    pub component: ids::ComponentId,
    pub goal: String, // one sentence, <= 240 chars
    pub depends_on: Vec<ids::TaskId>,
    pub conflicts_with: Vec<ids::TaskId>,
    pub files_write: Vec<String>, // relative paths or globs (*, **, ?)
    pub files_read: Vec<String>,
    pub contracts: Vec<ids::ContractId>,
    pub locks: Vec<ids::LockName>,
    pub steps: Vec<String>,
    pub boundaries: Vec<String>,
    pub hints: Vec<String>,
    pub examples: Vec<Example>,
    pub pitfalls: Vec<String>,
    pub checks: Vec<Check>,
    pub difficulty: u8, // 1..=5
    pub est_context_tokens: u64,
    /// agent for this task, an id from the catalog given to the planner; absent → NOX picks
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent: Option<String>,
    /// extra skills for this task (catalog ids), on top of the agent's own
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Example {
    pub input: String,
    pub output: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TaskGroup {
    pub id: String, // "G<n>"
    pub name: String,
    pub task_ids: Vec<ids::TaskId>,
    pub integration_checks: Vec<Check>,
}

/// Validated task graph (NOX spec 2.3.1).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Plan {
    pub plan_version: u32,
    pub design_version: u32,
    pub tasks: Vec<TaskCard>,
    pub groups: Vec<TaskGroup>,
}

/// The planner's answer to a split request (ladder R4, NOX spec 2.11.3): the cards that replace the
/// task. Ids are `<parent>.<n>`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SplitReply {
    pub children: Vec<TaskCard>,
}

/// The planner's answer to a replan request (ladder R6, NOX spec 2.11.3): the tasks that take the
/// place of everything not finished, and the groups that list them. Ids are new (`T<n>`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReplanReply {
    pub tasks: Vec<TaskCard>,
    pub groups: Vec<TaskGroup>,
}

// ---------------------------------------------------------------- events

/// Event envelope (NOX spec 2.6). `seq` assigned by the store.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Event {
    pub seq: u64,
    pub v: u32,
    pub run_id: ids::RunId,
    pub ts: Timestamp,
    pub task_id: Option<ids::TaskId>,
    pub attempt: Option<ids::Attempt>,
    pub candidate: Option<ids::Candidate>,
    pub payload: EventPayload,
}

impl Event {
    pub fn kind(&self) -> &'static str {
        self.payload.kind_str()
    }
}

/// Payload types are Rust enums with `#[serde(tag="kind")]`; unknown future kinds
/// deserialize into `Unknown{raw}` and are skipped by the reducer (forward compatibility).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind")]
pub enum EventPayload {
    ProjectInitialized {
        root_path: String,
    },
    RunCreated {
        goal: String,
        config_hash: String,
    },
    DesignRequested {
        request_id: ids::RequestId,
        prompt_artifact: Option<ids::Hash>,
        planner_kind: PlannerKind,
        /// prompt template version, e.g. `planner_design_v1`
        #[serde(default)]
        prompt_version: Option<String>,
    },
    DesignReceived {
        request_id: ids::RequestId,
        raw_artifact: Option<ids::Hash>,
        parsed_artifact: Option<ids::Hash>,
        lint_errors: Vec<serde_json::Value>,
    },
    DesignApproved {
        design_version: u32,
        note: Option<String>,
    },
    DesignRejected {
        design_version: u32,
        note: Option<String>,
    },
    IntegrationProvisioned {
        branch: String,
        worktree: String,
        base_commit: String,
    },
    StubsCommitted {
        commit: String,
        files: Vec<String>,
    },
    PlanRequested {
        request_id: ids::RequestId,
        prompt_artifact: Option<ids::Hash>,
        planner_kind: PlannerKind,
        /// prompt template version, e.g. `planner_decompose_v1`
        #[serde(default)]
        prompt_version: Option<String>,
    },
    PlanReceived {
        request_id: ids::RequestId,
        raw_artifact: Option<ids::Hash>,
        parsed_artifact: Option<ids::Hash>,
        lint_errors: Vec<serde_json::Value>,
    },
    PlanAccepted {
        plan_artifact: Option<ids::Hash>,
        task_count: u32,
        group_count: u32,
    },
    TaskCreated {
        card_artifact: Option<ids::Hash>,
        parent: Option<ids::TaskId>,
        /// the card itself, so the pure reducer knows deps/writes/locks without artifact I/O
        #[serde(default)]
        card: Option<Box<TaskCard>>,
        #[serde(default)]
        group_id: Option<String>,
    },
    TaskReady {
        reason: Option<String>,
    },
    TaskBlocked {
        reason: Option<String>,
    },
    TaskUnblocked {
        reason: Option<String>,
    },
    ModelSelected {
        model_id: ids::ModelId,
        level: u8,
        edit_format: EditFormat,
        candidates_k: u32,
        reasons: Vec<String>,
        rng_seed: u64,
    },
    LessonsFetched {
        lesson_ids: Vec<i64>,
    },
    ContextBuilt {
        prompt_artifact: Option<ids::Hash>,
        est_tokens: u64,
        included_files: Vec<String>,
        dropped_sections: Vec<String>,
    },
    TaskDispatched {
        executor_id: ids::ExecutorId,
        resources_granted: serde_json::Value,
        base_commit: String,
    },
    WorktreeCreated {
        path: String,
        branch: String,
        base_commit: String,
    },
    AttemptStarted {
        model_id: ids::ModelId,
        level: u8,
        prompt_hash: ids::Hash,
    },
    AdapterProgress {
        message: String,
    },
    AttemptFinished {
        status: AdapterRunStatus,
        summary: Option<String>,
        output_artifact: Option<ids::Hash>,
        /// tokens the agent reported (in + out), when it did
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tokens: Option<u64>,
    },
    DiffComputed {
        diff_artifact: Option<ids::Hash>,
        files_changed: Vec<String>,
        lines_added: u64,
        lines_removed: u64,
    },
    BoundaryViolation {
        paths: Vec<String>,
    },
    CheckStarted {
        check_id: ids::CheckId,
        phase: CheckPhase,
    },
    CheckFinished {
        check_id: ids::CheckId,
        phase: CheckPhase,
        status: CheckStatus,
        duration_ms: u64,
        output_artifact: Option<ids::Hash>,
        normalized_error_sig: Option<ids::Hash>,
    },
    ChecksFinished {
        phase: CheckPhase,
        all_passed: bool,
        failed_check_ids: Vec<ids::CheckId>,
        skipped_check_ids: Vec<ids::CheckId>,
    },
    FailureClassified {
        class: FailureClass,
        signature: ids::Hash,
        evidence_excerpt: String,
    },
    LadderAdvanced {
        from_rung: u8,
        to_rung: u8,
        change: serde_json::Value,
    },
    TaskSplit {
        children: Vec<ids::TaskId>,
        plan_patch_artifact: Option<ids::Hash>,
    },
    ReplanRequested {
        failure_report_artifact: Option<ids::Hash>,
        frozen_task_ids: Vec<ids::TaskId>,
    },
    ReplanApplied {
        failure_report_artifact: Option<ids::Hash>,
        frozen_task_ids: Vec<ids::TaskId>,
        /// the tasks the replan created (their `TaskCreated` came first); every other task that
        /// is not frozen and not finished is superseded
        #[serde(default)]
        new_task_ids: Vec<ids::TaskId>,
    },
    MergeQueued {
        queue_position: u32,
    },
    MergeStarted {
        integration_head: String,
    },
    RebaseResult {
        ok: bool,
        conflicting_files: Vec<String>,
    },
    MergeSucceeded {
        new_head: String,
        old_head: String,
    },
    MergeFailed {
        reason: MergeFailureReason,
        details_artifact: Option<ids::Hash>,
    },
    CheckpointPassed {
        commit: String,
        merged_task_ids: Vec<ids::TaskId>,
    },
    CheckpointFailed {
        commit: String,
        failed_check_ids: Vec<ids::CheckId>,
    },
    BisectStep {
        commit: String,
        verdict: String,
    },
    BisectResult {
        culprit_task_id: Option<ids::TaskId>,
        culprit_commit: String,
    },
    IntegrationReset {
        to_commit: String,
        invalidated_task_ids: Vec<ids::TaskId>,
        requeued_task_ids: Vec<ids::TaskId>,
    },
    ResourceSample {
        free_ram_mb: u64,
        cpu_load_pct: Option<f32>,
        endpoints: serde_json::Value,
    },
    BackoffScheduled {
        target: String,
        delay_ms: u64,
        reason: String,
    },
    ModelCircuitOpened {
        model_id: ids::ModelId,
    },
    ModelCircuitClosed {
        model_id: ids::ModelId,
    },
    LessonRecorded {
        lesson_id: i64,
        signature: ids::Hash,
    },
    RunPaused {
        reason: Option<String>,
    },
    RunResumed {
        reason: Option<String>,
    },
    RunAborted {
        reason: Option<String>,
    },
    RunFinished {
        reason: Option<String>,
    },
    InvariantViolation {
        machine: String,
        from: String,
        event: String,
        detail: String,
    },
    IntegrationDiverged {
        expected: String,
        actual: String,
    },
    UserCommand {
        name: UserCommandName,
        args: serde_json::Value,
    },
    // ---- Phase 8 additions ----
    EdgeAdded {
        task_id: ids::TaskId,
        other_id: ids::TaskId,
        edge_kind: String,
        reason: String,
    }, // spec field `kind` renamed `edge_kind`: conflicts with serde tag="kind"
    ConflictDetected {
        task_id: ids::TaskId,
        files: Vec<String>,
        with_task_ids: Vec<ids::TaskId>,
    },
    LockAcquired {
        task_id: ids::TaskId,
        locks: Vec<ids::LockName>,
    },
    LockReleased {
        task_id: ids::TaskId,
        locks: Vec<ids::LockName>,
    },
    GrantIssued {
        task_id: ids::TaskId,
        resources: serde_json::Value,
    },
    GrantReleased {
        task_id: ids::TaskId,
    },
    // ---- Phase 7 additions ----
    RedValidated {
        task_id: ids::TaskId,
        outcome: String,
        check_id: Option<ids::CheckId>,
        excerpt: Option<String>,
    },
    CandidateScored {
        task_id: ids::TaskId,
        attempt: ids::Attempt,
        candidate: ids::Candidate,
        passed_checks: u32,
        failed_checks: u32,
        diff_lines: u64,
        selected: bool,
    },
    LessonUsed {
        task_id: ids::TaskId,
        attempt: ids::Attempt,
        lesson_id: i64,
    },
    CritiqueReceived {
        request_id: ids::RequestId,
        issues: serde_json::Value,
        patch_artifact: Option<ids::Hash>,
    },
    LevelAdapted {
        model_id: ids::ModelId,
        task_kind: TaskKind,
        from: u8,
        to: u8,
        reason: String,
    }, // spec field `kind` renamed `task_kind`: conflicts with serde tag="kind"
    /// Forward compatibility: unknown future kinds; reducer skips.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AdapterRunStatus {
    Produced,
    Failed,
    Timeout,
    Crashed,
    Cancelled,
}

impl EventPayload {
    /// Kind string as serialized (snake_case for NOX names; `Unknown` for `Unknown`).
    pub fn kind_str(&self) -> &'static str {
        match self {
            EventPayload::ProjectInitialized { .. } => "ProjectInitialized",
            EventPayload::RunCreated { .. } => "RunCreated",
            EventPayload::DesignRequested { .. } => "DesignRequested",
            EventPayload::DesignReceived { .. } => "DesignReceived",
            EventPayload::DesignApproved { .. } => "DesignApproved",
            EventPayload::DesignRejected { .. } => "DesignRejected",
            EventPayload::IntegrationProvisioned { .. } => "IntegrationProvisioned",
            EventPayload::StubsCommitted { .. } => "StubsCommitted",
            EventPayload::PlanRequested { .. } => "PlanRequested",
            EventPayload::PlanReceived { .. } => "PlanReceived",
            EventPayload::PlanAccepted { .. } => "PlanAccepted",
            EventPayload::TaskCreated { .. } => "TaskCreated",
            EventPayload::TaskReady { .. } => "TaskReady",
            EventPayload::TaskBlocked { .. } => "TaskBlocked",
            EventPayload::TaskUnblocked { .. } => "TaskUnblocked",
            EventPayload::ModelSelected { .. } => "ModelSelected",
            EventPayload::LessonsFetched { .. } => "LessonsFetched",
            EventPayload::ContextBuilt { .. } => "ContextBuilt",
            EventPayload::TaskDispatched { .. } => "TaskDispatched",
            EventPayload::WorktreeCreated { .. } => "WorktreeCreated",
            EventPayload::AttemptStarted { .. } => "AttemptStarted",
            EventPayload::AdapterProgress { .. } => "AdapterProgress",
            EventPayload::AttemptFinished { .. } => "AttemptFinished",
            EventPayload::DiffComputed { .. } => "DiffComputed",
            EventPayload::BoundaryViolation { .. } => "BoundaryViolation",
            EventPayload::CheckStarted { .. } => "CheckStarted",
            EventPayload::CheckFinished { .. } => "CheckFinished",
            EventPayload::ChecksFinished { .. } => "ChecksFinished",
            EventPayload::FailureClassified { .. } => "FailureClassified",
            EventPayload::LadderAdvanced { .. } => "LadderAdvanced",
            EventPayload::TaskSplit { .. } => "TaskSplit",
            EventPayload::ReplanRequested { .. } => "ReplanRequested",
            EventPayload::ReplanApplied { .. } => "ReplanApplied",
            EventPayload::MergeQueued { .. } => "MergeQueued",
            EventPayload::MergeStarted { .. } => "MergeStarted",
            EventPayload::RebaseResult { .. } => "RebaseResult",
            EventPayload::MergeSucceeded { .. } => "MergeSucceeded",
            EventPayload::MergeFailed { .. } => "MergeFailed",
            EventPayload::CheckpointPassed { .. } => "CheckpointPassed",
            EventPayload::CheckpointFailed { .. } => "CheckpointFailed",
            EventPayload::BisectStep { .. } => "BisectStep",
            EventPayload::BisectResult { .. } => "BisectResult",
            EventPayload::IntegrationReset { .. } => "IntegrationReset",
            EventPayload::ResourceSample { .. } => "ResourceSample",
            EventPayload::BackoffScheduled { .. } => "BackoffScheduled",
            EventPayload::ModelCircuitOpened { .. } => "ModelCircuitOpened",
            EventPayload::ModelCircuitClosed { .. } => "ModelCircuitClosed",
            EventPayload::LessonRecorded { .. } => "LessonRecorded",
            EventPayload::RunPaused { .. } => "RunPaused",
            EventPayload::RunResumed { .. } => "RunResumed",
            EventPayload::RunAborted { .. } => "RunAborted",
            EventPayload::RunFinished { .. } => "RunFinished",
            EventPayload::InvariantViolation { .. } => "InvariantViolation",
            EventPayload::IntegrationDiverged { .. } => "IntegrationDiverged",
            EventPayload::UserCommand { .. } => "UserCommand",
            EventPayload::EdgeAdded { .. } => "EdgeAdded",
            EventPayload::ConflictDetected { .. } => "ConflictDetected",
            EventPayload::LockAcquired { .. } => "LockAcquired",
            EventPayload::LockReleased { .. } => "LockReleased",
            EventPayload::GrantIssued { .. } => "GrantIssued",
            EventPayload::GrantReleased { .. } => "GrantReleased",
            EventPayload::RedValidated { .. } => "RedValidated",
            EventPayload::CandidateScored { .. } => "CandidateScored",
            EventPayload::LessonUsed { .. } => "LessonUsed",
            EventPayload::CritiqueReceived { .. } => "CritiqueReceived",
            EventPayload::LevelAdapted { .. } => "LevelAdapted",
            EventPayload::Unknown => "Unknown",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UserCommandName {
    Retry,
    Abandon,
    SetLevel,
    Pause,
    Resume,
    Approve,
    Reject,
}

/// An event to append; `seq` is assigned by the store.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NewEvent {
    pub run_id: ids::RunId,
    pub ts: Timestamp,
    pub task_id: Option<ids::TaskId>,
    pub attempt: Option<ids::Attempt>,
    pub candidate: Option<ids::Candidate>,
    pub payload: EventPayload,
}

// ---------------------------------------------------------------- commands

/// Commands are requests for side effects; runtime executes then emits result events.
/// Commands never mutate state directly (NOX spec 2.4.1).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Command {
    CallPlanner {
        request_id: ids::RequestId,
        kind: PlannerKind,
        prompt_artifact: Option<ids::Hash>,
    },
    ValidateArtifact {
        request_id: ids::RequestId,
        schema: String,
        artifact: Option<ids::Hash>,
    },
    ShowForApproval {
        design_artifact: Option<ids::Hash>,
    },
    ProvisionIntegration {
        run_id: ids::RunId,
        base_ref: String,
    },
    CommitStubs {
        files: Vec<String>,
    },
    ComputeContext {
        task_id: ids::TaskId,
        attempt: ids::Attempt,
        level: u8,
        model: ids::ModelId,
    },
    CreateWorktree {
        task_id: ids::TaskId,
        attempt: ids::Attempt,
        candidate: ids::Candidate,
        base_commit: String,
    },
    RunAdapter {
        task_id: ids::TaskId,
        attempt: ids::Attempt,
        candidate: ids::Candidate,
        executor: ids::ExecutorId,
        rendered_prompt_artifact: Option<ids::Hash>,
        timeout_s: u64,
    },
    CancelAttempt {
        task_id: ids::TaskId,
        attempt: ids::Attempt,
        candidate: ids::Candidate,
        grace_s: u64,
    },
    ComputeDiff {
        task_id: ids::TaskId,
        attempt: ids::Attempt,
        candidate: ids::Candidate,
    },
    RunChecks {
        task_id: ids::TaskId,
        attempt: ids::Attempt,
        candidate: ids::Candidate,
        check_ids: Vec<ids::CheckId>,
        phase: CheckPhase,
    },
    EnqueueMerge {
        task_id: ids::TaskId,
        attempt: ids::Attempt,
        candidate: ids::Candidate,
    },
    RebaseBranch {
        task_id: ids::TaskId,
        attempt: ids::Attempt,
        candidate: ids::Candidate,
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
        task_id: ids::TaskId,
        attempt: ids::Attempt,
        candidate: ids::Candidate,
        delete_branch: bool,
    },
    RecordLesson {
        signature: ids::Hash,
        fix_ref: Option<String>,
        extra: serde_json::Value,
    },
    LookupLessons {
        task_id: ids::TaskId,
        signature: ids::Hash,
    },
    SampleResources,
    WriteReport {
        run_id: ids::RunId,
    },
    Notify {
        level: String,
        message: String,
    },
    ScheduleWakeup {
        at: Timestamp,
        reason: String,
    },
    /// Phase 8.
    SelectModel {
        task_id: ids::TaskId,
        attempt: ids::Attempt,
        exclude: Vec<ids::ModelId>,
    },
    /// Phase 8 `DispatchTask` (runtime command; see spec 8.3/8.4).
    DispatchTask {
        task_id: ids::TaskId,
        base_commit: String,
        grants: serde_json::Value,
    },
}

// ---------------------------------------------------------------- adapter RPC (2.10)

pub const PROTOCOL_VERSION: &str = "1";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JsonRpcRequest<P> {
    pub jsonrpc: String, // "2.0"
    pub id: u64,
    pub method: String,
    pub params: P,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JsonRpcNotification<P> {
    pub jsonrpc: String,
    pub method: String,
    pub params: P,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JsonRpcResponse<R> {
    pub jsonrpc: String,
    pub id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<R>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<JsonRpcError>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JsonRpcError {
    pub code: i64,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}

/// JSON-RPC error codes (NOX spec 2.10).
/// Child-process spawning shared by every crate that starts processes.
pub mod spawn {
    use std::process::{Child, Command, Output, Stdio};
    use std::sync::Mutex;

    static LOCK: Mutex<()> = Mutex::new(());

    /// macOS has no `pipe2`: std creates a child's pipes and only then marks them close-on-exec, so
    /// a process spawned by another thread in between inherits them. A long-lived adapter holding
    /// the write end of `git`'s stdout makes that `git` call block until the adapter exits. Every
    /// spawn in the process goes through this lock so no pipe is ever inheritable during a spawn.
    pub fn spawn(cmd: &mut Command) -> std::io::Result<Child> {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        cmd.spawn()
    }

    /// `Command::output` through [`spawn`] (stdin null, stdout/stderr captured).
    pub fn output(cmd: &mut Command) -> std::io::Result<Output> {
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        spawn(cmd)?.wait_with_output()
    }

    /// `std::fs::canonicalize` returns `\\?\C:\...` on Windows. git (`worktree add`) and most
    /// tools reject that form, so drop the prefix from plain drive paths before handing a path to
    /// a child process. Other paths, and every path on Unix, come back unchanged.
    pub fn plain_path(p: &std::path::Path) -> std::path::PathBuf {
        #[cfg(windows)]
        {
            if let Some(rest) = p.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
                if rest.as_bytes().get(1) == Some(&b':') {
                    return std::path::PathBuf::from(rest);
                }
            }
        }
        p.to_path_buf()
    }

    /// Fire-and-wait without pipes (e.g. `kill`): nothing to inherit, so no lock needed.
    pub fn quiet_status(cmd: &mut Command) -> std::io::Result<std::process::ExitStatus> {
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
    }
}

pub mod rpc_error {
    pub const MODEL_UNREACHABLE: i64 = -32001;
    pub const RATE_LIMITED: i64 = -32002;
    pub const WORKDIR_INVALID: i64 = -32003;
    pub const UNSUPPORTED_EDIT_FORMAT: i64 = -32004;
    pub const INTERNAL_ADAPTER_ERROR: i64 = -32005;
    /// the agent behind the adapter cannot work here and will not recover by itself
    /// (binary missing, credentials expired, quota or credits exhausted) → ENV
    pub const AGENT_ENV: i64 = -32006;
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InitializeParams {
    pub protocol_version: String,
    pub nox_version: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InitializeResult {
    pub protocol_version: String,
    pub name: String,
    pub version: String,
    pub capabilities: AdapterCapabilities,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AdapterCapabilities {
    pub cancel: bool,
    pub streaming_progress: bool,
    pub models: Vec<String>, // ids or ["*"]
    pub edit_formats: Vec<EditFormat>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunTaskParams {
    pub task_id: ids::TaskId,
    pub attempt: ids::Attempt,
    pub candidate: ids::Candidate,
    pub workdir: String,
    pub prompt: String,
    pub model: RunTaskModel,
    pub edit_format: EditFormat,
    pub allowed_write_globs: Vec<String>,
    pub timeout_s: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunTaskModel {
    pub id: ids::ModelId,
    pub endpoint: String,
    pub api_key_env: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdapterStatus {
    Completed,
    GaveUp,
    Error,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunTaskResult {
    pub status: AdapterStatus,
    pub summary: String, // <=500 chars
    pub tokens_in: u64,
    pub tokens_out: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProgressParams {
    pub task_id: ids::TaskId,
    pub attempt: ids::Attempt,
    pub candidate: ids::Candidate,
    pub message: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CancelParams {
    pub task_id: ids::TaskId,
    pub attempt: ids::Attempt,
    pub candidate: ids::Candidate,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CancelResult {
    pub cancelled: bool,
}

// ---------------------------------------------------------------- JSON schemas

/// Regenerate committed `schemas/*.json` from these types; a test fails if they drift.
pub fn schema_for<T: schemars::JsonSchema>() -> serde_json::Value {
    let s = schemars::schema_for!(T);
    serde_json::to_value(s).expect("schema serializes")
}

pub fn design_schema() -> serde_json::Value {
    schema_for::<Design>()
}
pub fn plan_schema() -> serde_json::Value {
    schema_for::<Plan>()
}
pub fn task_card_schema() -> serde_json::Value {
    schema_for::<TaskCard>()
}
pub fn split_schema() -> serde_json::Value {
    schema_for::<SplitReply>()
}
pub fn replan_schema() -> serde_json::Value {
    schema_for::<ReplanReply>()
}
pub fn check_schema() -> serde_json::Value {
    schema_for::<Check>()
}
pub fn event_schema() -> serde_json::Value {
    schema_for::<Event>()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_event_kind_deserializes_to_unknown() {
        let raw = serde_json::json!({
            "kind": "SomeFutureKindNotKnown",
            "whatever": 1
        });
        let p: EventPayload = serde_json::from_value(raw).unwrap();
        assert_eq!(p, EventPayload::Unknown);
    }

    #[test]
    fn check_is_tagged_by_type() {
        let c: Check = serde_json::from_value(serde_json::json!({
            "id":"T1-c1","tier":"O4","type":"command","argv":["pytest","-q"],"cwd":".","timeout_s":120,
            "expect":{"exit_code":0}
        })).unwrap();
        assert_eq!(c.kind(), CheckType::Command);
        assert_eq!(c.tier(), OracleTier::O4);
    }

    #[test]
    fn event_payload_tagged_kind() {
        let p = EventPayload::RunCreated {
            goal: "g".into(),
            config_hash: "h".into(),
        };
        let v = serde_json::to_value(&p).unwrap();
        assert_eq!(v["kind"], "RunCreated");
    }
}
