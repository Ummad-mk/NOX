//! `State` plain data (no handles/channels) + `step()` pure reducer (NOX spec 2.4/2.5). No I/O, no clock, no RNG.

use nox_protocol::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub run: RunState,
    pub tasks: BTreeMap<String, TaskState>,
    /// integration head commit
    pub integration_head: String,
    pub merge_queue: Vec<MergeItem>,
    pub resource_snapshot: ResourceSnapshot,
    pub router_decisions: BTreeMap<String, String>,
    pub counters: Counters,
    pub config: CoreConfig,
    pub merges_since_checkpoint: u32,
    pub attempts_run: u32,
    pub paused: bool,
    /// merges since the last green checkpoint, in order (bisect + reset input, spec 8.7/8.8)
    #[serde(default)]
    pub merged: Vec<MergeRecord>,
    /// capacity and health per endpoint (spec 2.14 / 8.9), from the log
    #[serde(default)]
    pub endpoints: BTreeMap<String, EndpointHealth>,
}

/// What the log says about one endpoint's availability (`capacity::hold` reads it).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EndpointHealth {
    /// consecutive adapter INFRA failures (reset by any attempt that finishes normally)
    pub failures: u32,
    /// no grant before this (Unix ms, from `BackoffScheduled`)
    pub backoff_until_ms: i64,
    /// circuit open until (Unix ms); past it the circuit is half-open: one probe at a time
    pub open_until_ms: Option<i64>,
    /// grant times (Unix ms), last 24 h: rpm bucket and daily cap
    pub grants: Vec<i64>,
    /// (finish time, tokens) of attempts in the last minute: tpm bucket
    pub tokens: Vec<(i64, u64)>,
}

/// One `MergeSucceeded` since the last green checkpoint.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MergeRecord {
    pub task_id: String,
    pub attempt: u32,
    pub branch: String,
    pub old_head: String,
    pub new_head: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RunState {
    pub status: RunStatus,
    pub run_id: i64,
    pub design_version: u32,
    pub plan_version: u32,
    pub replans_used: u32,
    pub dynamic_cap: u32,
    /// `DesignRequested` events seen (request ids `R<run>-design-<n>`)
    #[serde(default)]
    pub design_requests: u32,
    /// `PlanRequested` events seen (request ids `R<run>-decompose-<n>`)
    #[serde(default)]
    pub plan_requests: u32,
    /// split requests seen (request ids `R<run>-split-<task>-<n>`)
    #[serde(default)]
    pub split_requests: u32,
    /// replan requests seen (request ids `R<run>-replan-<n>`)
    #[serde(default)]
    pub replan_requests: u32,
    /// the open replan request: while it is, nothing new is dispatched (ladder R6)
    #[serde(default)]
    pub replan_open: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TaskState {
    pub id: String,
    pub kind: TaskKind,
    pub component: String,
    pub difficulty: u8,
    pub status: TaskStatus,
    pub depends_on: Vec<String>,
    pub conflicts_with: Vec<String>,
    pub files_write: Vec<String>,
    pub files_read: Vec<String>,
    pub locks: Vec<String>,
    pub contracts: Vec<String>,
    pub attempts_counted: u32,
    pub attempts_total: u32,
    pub conflict_requeues: u32,
    pub rung: u8,
    pub level: u8,
    pub model_id: Option<String>,
    pub excluded_models: Vec<String>,
    /// ladder R5: only endpoints of at least this rank may take the task (0 = any)
    #[serde(default)]
    pub min_rank: u32,
    /// ladder R3: later attempts get the wide context
    #[serde(default)]
    pub wide_context: bool,
    pub signature_history: Vec<String>,
    pub group_id: String,
    pub seq: u64,
    pub in_flight: Option<AttemptState>,
    /// locks held since `LockAcquired` (released at enqueue or terminal outcome)
    #[serde(default)]
    pub locks_held: Vec<String>,
    /// resources granted at dispatch (`GrantIssued`), released with the locks
    #[serde(default)]
    pub granted: bool,
    /// RAM the grant reserved (`GrantIssued.resources.ram_mb`)
    #[serde(default)]
    pub granted_ram_mb: u64,
    /// seq of the `GrantIssued` (compared with the last resource sample)
    #[serde(default)]
    pub grant_seq: u64,
    /// consecutive INFRA failures (free restarts; capped to avoid livelock)
    #[serde(default)]
    pub infra_failures: u32,
    /// hard `depends_on` edges added after repeated merge conflicts (spec 8.6 conflict policy)
    #[serde(default)]
    pub hard_edges: u32,
    /// failures per class name (ladder input: second INTEGRATION_FAILURE, second TIMEOUT, ...)
    #[serde(default)]
    pub class_counts: BTreeMap<String, u32>,
    /// the last classified failure (class name, evidence excerpt), shown to the next attempt
    #[serde(default)]
    pub last_failure: Option<(String, String)>,
    /// ladder R4: the open split request this task waits for (it is `needs_human` meanwhile)
    #[serde(default)]
    pub split_request: Option<String>,
    /// ladder R6: the open replan request this task triggered (it is `needs_human` meanwhile)
    #[serde(default)]
    pub replan_request: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AttemptState {
    pub attempt: u32,
    pub candidate: u32,
    pub model_id: String,
    pub base_commit: String,
    pub branch: String,
    pub worktree: String,
    pub started_seq: u64,
    pub last_activity_seq: u64,
    pub model_selected: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MergeItem {
    pub task_id: String,
    pub attempt: u32,
    pub candidate: u32,
    pub branch: String,
    pub base_commit: String,
    pub enqueued_seq: u64,
    pub rebase_count: u32,
    pub status: MergeQueueStatus,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ResourceSnapshot {
    pub free_ram_mb: u64,
    /// seq of the `ResourceSample` that set `free_ram_mb`
    #[serde(default)]
    pub sample_seq: u64,
    pub cpu_load_pct: Option<f32>,
    pub endpoints: BTreeMap<String, EndpointSnapshot>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EndpointSnapshot {
    pub slots_free: u32,
    pub queue: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Counters {
    pub tasks_done: u32,
    pub tasks_total: u32,
    pub attempts_counted: u32,
    pub events: u64,
    pub last_checkpoint_commit: String,
    pub merges_since_checkpoint: u32,
}

/// nox-core-owned subset of config (no I/O; injected).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CoreConfig {
    pub max_attempts_per_task: u32,
    pub max_attempts_run: u32,
    pub max_split_depth: u32,
    pub max_replans_per_run: u32,
    pub max_parallel_agents: u32,
    pub max_parallel_checks: u32,
    pub min_free_ram_mb: u64,
    pub stall_timeout_s: u64,
    pub conflict_requeue_limit: u32,
    pub checkpoint_every_merges: u32,
    pub max_dependency_depth: u32,
    pub large_diff_lines: u32,
    pub max_tasks: u32,
    pub allowed_programs: Vec<String>,
    pub read_write_overlap_allow_frozen: bool,
    /// paths of the design's stubs: the frozen interfaces `allow_frozen` lets readers overlap
    #[serde(default)]
    pub frozen: Vec<String>,
    pub cascade_abandon: bool,
    pub read_write_overlap_serialize: bool,
    pub reroute_after_ticks: u32,
    pub starvation_ticks: u32,
    pub has_stronger_model: bool,
    /// parallel slots per executor/model endpoint (spec 8.3 `endpoint_slot`); absent → 1
    #[serde(default)]
    pub endpoint_slots: BTreeMap<String, u32>,
    /// consecutive INFRA failures of one task before `needs_human`
    #[serde(default = "d_infra_limit")]
    pub max_infra_failures: u32,
    /// resource profile per endpoint (spec 8.3); absent → cloud (no RAM cost)
    #[serde(default)]
    pub endpoints: BTreeMap<String, EndpointCfg>,
    /// how long `ModelCircuitOpened` keeps an endpoint closed to new grants
    #[serde(default = "d_circuit_open_s")]
    pub circuit_open_s: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndpointKind {
    Local,
    #[default]
    Cloud,
}

/// Resource profile of one endpoint (backend).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndpointCfg {
    pub kind: EndpointKind,
    /// total context of the model server (divided among its slots)
    #[serde(default)]
    pub context_window_tokens: u64,
    #[serde(default)]
    pub ram_per_1k_ctx_mb: u64,
    /// weights loaded once per endpoint
    #[serde(default)]
    pub ram_base_mb: u64,
    /// grants per minute (0 = unlimited)
    #[serde(default)]
    pub rpm_limit: u64,
    /// tokens per minute, from finished attempts (0 = unlimited)
    #[serde(default)]
    pub tpm_limit: u64,
    /// grants per UTC date (0 = unlimited)
    #[serde(default)]
    pub daily_request_cap: u64,
    /// escalation order (ladder R5): higher = stronger
    #[serde(default)]
    pub rank: u32,
    /// level a task restarts at after escalating here; 0 = keep its level
    #[serde(default)]
    pub default_level: u8,
    /// task kinds this endpoint accepts (snake_case); empty = all
    #[serde(default)]
    pub kinds: Vec<String>,
}

fn d_infra_limit() -> u32 {
    3
}

fn d_circuit_open_s() -> u64 {
    600
}

impl Default for CoreConfig {
    fn default() -> Self {
        Self {
            max_attempts_per_task: 6,
            max_attempts_run: 150,
            max_split_depth: 2,
            max_replans_per_run: 2,
            max_parallel_agents: 1,
            max_parallel_checks: 1,
            min_free_ram_mb: 2048,
            stall_timeout_s: 900,
            conflict_requeue_limit: 3,
            checkpoint_every_merges: 5,
            max_dependency_depth: 40,
            large_diff_lines: 400,
            max_tasks: 400,
            allowed_programs: vec![],
            read_write_overlap_allow_frozen: false,
            frozen: vec![],
            cascade_abandon: false,
            read_write_overlap_serialize: true,
            reroute_after_ticks: 10,
            starvation_ticks: 20,
            has_stronger_model: false,
            endpoint_slots: BTreeMap::new(),
            max_infra_failures: 3,
            endpoints: BTreeMap::new(),
            circuit_open_s: 600,
        }
    }
}

impl State {
    pub fn new(run_id: i64) -> State {
        State {
            run: RunState {
                status: RunStatus::Created,
                run_id,
                design_version: 0,
                plan_version: 0,
                replans_used: 0,
                dynamic_cap: 1,
                design_requests: 0,
                plan_requests: 0,
                split_requests: 0,
                replan_requests: 0,
                replan_open: None,
            },
            tasks: BTreeMap::new(),
            integration_head: String::new(),
            merge_queue: vec![],
            resource_snapshot: ResourceSnapshot::default(),
            router_decisions: BTreeMap::new(),
            counters: Counters::default(),
            config: CoreConfig::default(),
            merges_since_checkpoint: 0,
            attempts_run: 0,
            paused: false,
            merged: vec![],
            endpoints: BTreeMap::new(),
        }
    }
}

impl TaskState {
    pub fn new(
        id: &str,
        kind: TaskKind,
        component: &str,
        difficulty: u8,
        depends_on: Vec<String>,
    ) -> TaskState {
        TaskState {
            id: id.into(),
            kind,
            component: component.into(),
            difficulty,
            status: TaskStatus::Pending,
            depends_on,
            conflicts_with: vec![],
            files_write: vec![],
            files_read: vec![],
            locks: vec![],
            contracts: vec![],
            attempts_counted: 0,
            attempts_total: 0,
            conflict_requeues: 0,
            rung: 0,
            level: 4,
            model_id: None,
            excluded_models: vec![],
            min_rank: 0,
            wide_context: false,
            signature_history: vec![],
            group_id: String::new(),
            seq: 0,
            in_flight: None,
            locks_held: vec![],
            granted: false,
            granted_ram_mb: 0,
            grant_seq: 0,
            infra_failures: 0,
            hard_edges: 0,
            class_counts: BTreeMap::new(),
            last_failure: None,
            split_request: None,
            replan_request: None,
        }
    }

    /// Build from a plan card (`TaskCreated.card`).
    pub fn from_card(card: &TaskCard, group_id: &str, seq: u64) -> TaskState {
        let mut t = TaskState::new(
            &card.id,
            card.kind,
            &card.component,
            card.difficulty.clamp(1, 5),
            card.depends_on.clone(),
        );
        t.conflicts_with = card.conflicts_with.clone();
        t.files_write = card.files_write.clone();
        t.files_read = card.files_read.clone();
        t.locks = card.locks.clone();
        t.contracts = card.contracts.clone();
        t.group_id = group_id.to_string();
        t.seq = seq;
        t
    }

    /// Statuses that form the active set `A` (spec 8.2).
    pub fn is_active(&self) -> bool {
        matches!(
            self.status,
            TaskStatus::Running
                | TaskStatus::Verifying
                | TaskStatus::Verified
                | TaskStatus::Queued
                | TaskStatus::Merging
        )
    }

    pub fn ready(&self, tasks: &BTreeMap<String, TaskState>) -> bool {
        (self.status == TaskStatus::Ready
            && self.depends_on.iter().all(|d| {
                tasks
                    .get(d)
                    .map(|t| t.status == TaskStatus::Done)
                    .unwrap_or(false)
            }))
            || (self.status == TaskStatus::Pending
                && self.depends_on.iter().all(|d| {
                    tasks
                        .get(d)
                        .map(|t| t.status == TaskStatus::Done)
                        .unwrap_or(false)
                }))
    }
}

#[allow(dead_code)]
pub(crate) fn propagate_blocked(state: &mut State) {
    crate::schedule::propagate_blocked(state);
}
