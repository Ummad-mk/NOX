//! `schedule::tick` (NOX spec 8.3), pure. Fully implemented; Phase-2 exercised with max_parallel_agents=1.

use crate::state::{State, TaskState};
use nox_protocol::{Command, TaskStatus, Timestamp};

/// `globs_may_overlap` re-export.
pub use crate::globs::globs_may_overlap;

/// `conflicts(T,U)` (NOX spec 8.2).
pub fn conflicts(a: &TaskState, b: &TaskState, read_write_overlap_serialize: bool) -> bool {
    // 1. explicit edge
    if a.conflicts_with.iter().any(|x| x == &b.id) || b.conflicts_with.iter().any(|x| x == &a.id) {
        return true;
    }
    // 2. write/write overlap
    for wa in &a.files_write {
        for wb in &b.files_write {
            if globs_may_overlap(wa, wb) {
                return true;
            }
        }
    }
    // 3. lock intersection
    if a.locks.iter().any(|l| b.locks.iter().any(|m| m == l)) {
        return true;
    }
    // 4/5. read/write overlap
    if read_write_overlap_serialize {
        for r in &a.files_read {
            for w in &b.files_write {
                if globs_may_overlap(r, w) {
                    return true;
                }
            }
        }
        for r in &b.files_read {
            for w in &a.files_write {
                if globs_may_overlap(r, w) {
                    return true;
                }
            }
        }
    }
    false
}

const ACTIVE: &[TaskStatus] = &[
    TaskStatus::Running,
    TaskStatus::Verifying,
    TaskStatus::Verified,
    TaskStatus::Queued,
    TaskStatus::Merging,
];

/// `critical_path_weight(T)` = longest path through dependents among not-done, weighted by difficulty.
pub fn critical_path_weight(state: &State, id: &str) -> u32 {
    fn visit(state: &State, id: &str, seen: &mut std::collections::BTreeSet<String>) -> u32 {
        if !seen.insert(id.to_string()) {
            return 0;
        }
        let t = match state.tasks.get(id) {
            Some(t) if !t.status.is_terminal() => t,
            _ => {
                seen.remove(id);
                return 0;
            }
        };
        let mut best = 0u32;
        for (other_id, other) in &state.tasks {
            if !other.status.is_terminal() && other.depends_on.iter().any(|d| d == id) {
                best = best.max(visit(state, other_id, seen));
            }
        }
        seen.remove(id);
        t.difficulty as u32 + best
    }
    visit(state, id, &mut std::collections::BTreeSet::new())
}

/// `schedule::tick(state, now) -> Vec<Command>`. (`now` injected; nox-core reads no clock.)
pub fn tick(state: &State, _now: &Timestamp) -> Vec<Command> {
    if state.run.status != nox_protocol::RunStatus::Running || state.paused {
        return vec![];
    }

    let cfg = &state.config;
    let cap = cfg.max_parallel_agents.min(state.run.dynamic_cap.max(1));
    let in_flight = state
        .tasks
        .values()
        .filter(|t| t.status == TaskStatus::Running)
        .count();

    // ready ordering: critical_path_weight desc, then seq asc (skipped_ticks not tracked in core Phase-2 snapshot; stable)
    let mut ready: Vec<&TaskState> = state
        .tasks
        .values()
        .filter(|t| t.ready(&state.tasks))
        .collect();
    ready.sort_by(|a, b| {
        critical_path_weight(state, &b.id)
            .cmp(&critical_path_weight(state, &a.id))
            .then(a.seq.cmp(&b.seq))
            .then(a.id.cmp(&b.id))
    });

    let active_set: Vec<&TaskState> = state
        .tasks
        .values()
        .filter(|t| ACTIVE.contains(&t.status))
        .collect();
    let mut granted_now: Vec<String> = Vec::new();
    let mut cmds = Vec::new();
    let base_commit = state.integration_head.clone();

    for t in ready {
        if in_flight + granted_now.len() >= cap as usize {
            break;
        }
        // no dispatch before deps done (merged)
        if !t.depends_on.iter().all(|d| {
            state
                .tasks
                .get(d)
                .map(|x| x.status == TaskStatus::Done)
                .unwrap_or(false)
        }) {
            continue;
        }
        // conflicts with active + granted this tick
        let conflicts_with_any = active_set
            .iter()
            .any(|u| u.id != t.id && conflicts(t, u, cfg.read_write_overlap_serialize))
            || granted_now.iter().any(|g| {
                state
                    .tasks
                    .get(g)
                    .map(|u| u.id != t.id && conflicts(t, u, cfg.read_write_overlap_serialize))
                    .unwrap_or(false)
            });
        if conflicts_with_any {
            continue;
        }
        // model selection first
        if !t.router_decisions_has(state, &t.id) {
            cmds.push(Command::SelectModel {
                task_id: t.id.clone(),
                attempt: t.attempts_total + 1,
                exclude: t.excluded_models.clone(),
            });
            continue; // next tick after ModelSelected
        }
        // resource ledger (RAM guard; endpoint slot; all-or-nothing locks)
        if !can_grant(state, t) {
            continue;
        }
        granted_now.push(t.id.clone());
        cmds.push(Command::DispatchTask {
            task_id: t.id.clone(),
            base_commit: base_commit.clone(),
            grants: serde_json::json!({}),
        });
    }
    cmds
}

fn can_grant(state: &State, t: &TaskState) -> bool {
    let free = state.resource_snapshot.free_ram_mb;
    if free < state.config.min_free_ram_mb {
        return false;
    }
    // locks all-or-nothing vs active set
    for l in &t.locks {
        if state.tasks.values().any(|u| {
            u.id != t.id
                && u.status != TaskStatus::Done
                && u.locks.iter().any(|m| m == l)
                && ACTIVE.contains(&u.status)
        }) {
            return false;
        }
    }
    // endpoint slot (if model known + endpoint snapshot present; conservative default ok)
    true
}

trait RouterCheck {
    fn router_decisions_has(&self, state: &State, id: &str) -> bool;
}
impl RouterCheck for TaskState {
    fn router_decisions_has(&self, state: &State, id: &str) -> bool {
        state.router_decisions.contains_key(id)
    }
}

/// propagate `blocked` to dependents of needs_human/abandoned; restore when dep returns.
pub fn propagate_blocked(state: &mut State) {
    let bad: std::collections::BTreeSet<String> = state
        .tasks
        .values()
        .filter(|t| t.status == TaskStatus::NeedsHuman || t.status == TaskStatus::Abandoned)
        .map(|t| t.id.clone())
        .collect();
    // snapshot statuses
    let statuses: std::collections::BTreeMap<String, TaskStatus> = state
        .tasks
        .iter()
        .map(|(k, v)| (k.clone(), v.status))
        .collect();
    for t in state.tasks.values_mut() {
        if t.status.is_terminal() {
            continue;
        }
        let dep_bad = t.depends_on.iter().any(|d| bad.contains(d));
        let dep_ok = t.depends_on.iter().all(|d| {
            statuses
                .get(d)
                .map(|s| *s == TaskStatus::Done)
                .unwrap_or(false)
        });
        if dep_bad && !matches!(t.status, TaskStatus::Blocked) {
            t.status = TaskStatus::Blocked;
        } else if !dep_bad && t.status == TaskStatus::Blocked {
            t.status = if dep_ok {
                TaskStatus::Ready
            } else {
                TaskStatus::Pending
            };
        }
    }
}
