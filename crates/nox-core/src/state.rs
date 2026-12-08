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
    pub signature_history: Vec<String>,
    pub group_id: String,
    pub seq: u64,
    pub in_flight: Option<AttemptState>,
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
    pub cascade_abandon: bool,
    pub read_write_overlap_serialize: bool,
    pub reroute_after_ticks: u32,
    pub starvation_ticks: u32,
    pub has_stronger_model: bool,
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
            cascade_abandon: false,
            read_write_overlap_serialize: true,
            reroute_after_ticks: 10,
            starvation_ticks: 20,
            has_stronger_model: false,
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
            signature_history: vec![],
            group_id: String::new(),
            seq: 0,
            in_flight: None,
        }
    }
    pub fn ready(&self, tasks: &BTreeMap<String, TaskState>) -> bool {
        self.status == TaskStatus::Ready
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
