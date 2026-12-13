//! `schedule::tick` (NOX spec 8.3), pure: caps, conflicts against active ∪ granted-this-tick,
//! `SelectModel` before dispatch, per-endpoint slots, RAM guard, all-or-nothing locks,
//! starvation guard (`skipped_ticks` → `head_reservation`), endpoint capacity holds (buckets,
//! backoff, circuit) and rerouting a task whose endpoint stays saturated.

use crate::globs::overlap_is_frozen;
use crate::state::{CoreConfig, State, TaskState};
use nox_protocol::{Command, TaskStatus, Timestamp};
use std::collections::BTreeMap;

/// `globs_may_overlap` re-export.
pub use crate::globs::globs_may_overlap;

/// `conflicts(T,U)` (NOX spec 8.2).
pub fn conflicts(a: &TaskState, b: &TaskState, cfg: &CoreConfig) -> bool {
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
    // 4/5. read/write overlap: `serialize` blocks any overlap, `allow_frozen` all but a frozen stub
    let clash = |r: &str, w: &str| {
        globs_may_overlap(r, w)
            && (cfg.read_write_overlap_serialize
                || (cfg.read_write_overlap_allow_frozen && !overlap_is_frozen(r, w, &cfg.frozen)))
    };
    let reads_other = |reader: &TaskState, writer: &TaskState| {
        reader
            .files_read
            .iter()
            .any(|r| writer.files_write.iter().any(|w| clash(r, w)))
    };
    reads_other(a, b) || reads_other(b, a)
}

/// `critical_path_weight(T)` = longest path through dependents among not-done, weighted by difficulty.
pub fn critical_path_weight(state: &State, id: &str) -> u32 {
    weights(state).get(id).copied().unwrap_or(0)
}

/// Critical-path weights for every non-terminal task (memoised DFS over dependents).
pub fn weights(state: &State) -> BTreeMap<String, u32> {
    let mut dependents: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for t in state.tasks.values() {
        if t.status.is_terminal() {
            continue;
        }
        for d in &t.depends_on {
            dependents
                .entry(d.as_str())
                .or_default()
                .push(t.id.as_str());
        }
    }
    fn visit<'a>(
        id: &'a str,
        state: &'a State,
        dependents: &BTreeMap<&'a str, Vec<&'a str>>,
        memo: &mut BTreeMap<String, u32>,
        stack: &mut Vec<&'a str>,
    ) -> u32 {
        if let Some(w) = memo.get(id) {
            return *w;
        }
        let Some(t) = state.tasks.get(id).filter(|t| !t.status.is_terminal()) else {
            return 0;
        };
        if stack.contains(&id) {
            return 0; // cycle guard (plans are acyclic by lint P2)
        }
        stack.push(id);
        let best = dependents
            .get(id)
            .map(|ds| {
                ds.iter()
                    .map(|d| visit(d, state, dependents, memo, stack))
                    .max()
                    .unwrap_or(0)
            })
            .unwrap_or(0);
        stack.pop();
        let w = t.difficulty as u32 + best;
        memo.insert(id.to_string(), w);
        w
    }
    let mut memo = BTreeMap::new();
    for id in state.tasks.keys() {
        visit(id, state, &dependents, &mut memo, &mut Vec::new());
    }
    memo
}

/// Scheduler bookkeeping that only affects fairness (never safety): `skipped_ticks` per task and the
/// `head_reservation`. Owned by the runtime loop and passed to every tick; volatile across restarts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SchedMemo {
    pub skipped_ticks: BTreeMap<String, u32>,
    pub head_reservation: Option<String>,
}

/// Endpoint slots in use: tasks holding a grant on `model` (dispatched, not yet enqueued).
pub fn slots_in_use(state: &State, model: &str) -> u32 {
    state
        .tasks
        .values()
        .filter(|t| t.granted && t.model_id.as_deref() == Some(model))
        .count() as u32
}

fn slots_for(state: &State, model: &str) -> u32 {
    state.config.endpoint_slots.get(model).copied().unwrap_or(1)
}

/// Tasks currently holding agent capacity (`running`; spec 8.3 `in_flight`).
pub fn in_flight(state: &State) -> usize {
    state
        .tasks
        .values()
        .filter(|t| t.status == TaskStatus::Running)
        .count()
}

/// `schedule::tick(state, now) -> Vec<Command>` with a throwaway memo (tests / one-shot callers).
pub fn tick(state: &State, now: &Timestamp) -> Vec<Command> {
    tick_with(state, now, &mut SchedMemo::default())
}

/// `schedule::tick` (spec 8.3). Pure apart from updating `memo`.
pub fn tick_with(state: &State, now: &Timestamp, memo: &mut SchedMemo) -> Vec<Command> {
    if state.run.status != nox_protocol::RunStatus::Running || state.paused {
        return vec![];
    }
    let cfg = &state.config;
    let cap = cfg
        .max_parallel_agents
        .min(state.run.dynamic_cap.max(1))
        .max(1) as usize;
    let in_flight = in_flight(state);
    let w = weights(state);
    let now_ms = crate::capacity::ts_ms(now).unwrap_or(0);

    let mut ready: Vec<&TaskState> = state
        .tasks
        .values()
        .filter(|t| t.in_flight.is_none() && t.ready(&state.tasks))
        .collect();
    ready.sort_by(|a, b| {
        let wa = w.get(&a.id).copied().unwrap_or(0);
        let wb = w.get(&b.id).copied().unwrap_or(0);
        let sa = memo.skipped_ticks.get(&a.id).copied().unwrap_or(0);
        let sb = memo.skipped_ticks.get(&b.id).copied().unwrap_or(0);
        wb.cmp(&wa)
            .then(sb.cmp(&sa))
            .then(a.seq.cmp(&b.seq))
            .then(a.id.cmp(&b.id))
    });
    // a reservation for a task that is no longer ready is stale
    if let Some(h) = &memo.head_reservation {
        if !ready.iter().any(|t| &t.id == h) {
            memo.head_reservation = None;
        }
    }

    let active: Vec<&TaskState> = state.tasks.values().filter(|t| t.is_active()).collect();
    let mut granted: Vec<&TaskState> = Vec::new();
    let mut granted_slots: BTreeMap<String, u32> = BTreeMap::new();
    let mut granted_ram: u64 = 0;
    let mut cmds = Vec::new();

    for t in ready {
        if in_flight + granted.len() >= cap {
            break;
        }
        let blocked_by_conflict = active
            .iter()
            .chain(granted.iter())
            .any(|u| u.id != t.id && conflicts(t, u, cfg));
        if blocked_by_conflict {
            *memo.skipped_ticks.entry(t.id.clone()).or_default() += 1;
            continue;
        }
        let Some(model) = t
            .model_id
            .clone()
            .filter(|_| state.router_decisions.contains_key(&t.id))
        else {
            cmds.push(Command::SelectModel {
                task_id: t.id.clone(),
                attempt: t.attempts_total + 1,
                exclude: t.excluded_models.clone(),
            });
            continue;
        };
        let extra = granted_slots.get(&model).copied().unwrap_or(0);
        let need = crate::ledger::grant_ram(state, &model, extra as usize);
        // starvation guard (spec 8.3): while a reservation exists, others competing for a resource
        // it is missing wait: its endpoint, or RAM, which every local endpoint shares. RAM is only
        // saved up while a grant holds some: with none, waiting frees nothing and would stall the run
        if let Some(h) = memo.head_reservation.as_deref().filter(|h| *h != t.id) {
            let competes = match state.tasks.get(h).and_then(|ht| ht.model_id.as_deref()) {
                Some(m) => {
                    let h_need = crate::ledger::grant_ram(
                        state,
                        m,
                        granted_slots.get(m).copied().unwrap_or(0) as usize,
                    );
                    let ram_held = granted_ram > 0
                        || state
                            .tasks
                            .values()
                            .any(|u| u.granted && u.granted_ram_mb > 0);
                    m == model
                        || (need > 0
                            && h_need > 0
                            && ram_held
                            && !crate::ledger::ram_fits(state, granted_ram, h_need))
                }
                None => true,
            };
            if competes {
                continue;
            }
        }
        let used = slots_in_use(state, &model) + extra;
        let slot_ok = used < slots_for(state, &model);
        let held = crate::capacity::hold(state, &model, now_ms, extra);
        let ram_ok = crate::ledger::ram_fits(state, granted_ram, need);
        let locks_ok = t.locks.iter().all(|l| {
            !state
                .tasks
                .values()
                .chain(granted.iter().copied())
                .any(|u| u.id != t.id && u.locks_held.contains(l))
                && !granted.iter().any(|u| u.locks.contains(l))
        });
        if !(slot_ok && ram_ok && locks_ok) || held.is_some() {
            let n = memo.skipped_ticks.entry(t.id.clone()).or_default();
            *n += 1;
            if *n >= cfg.starvation_ticks.max(1) && memo.head_reservation.is_none() {
                memo.head_reservation = Some(t.id.clone());
            }
            // the endpoint, not this task, is the bottleneck: ask for another one that accepts the
            // task (the runtime keeps the current routing when none is free)
            let saturated = !slot_ok || held.is_some();
            let now_too = held.map(|h| h.reroute_now()).unwrap_or(false);
            if saturated && (now_too || (*n).is_multiple_of(cfg.reroute_after_ticks.max(1))) {
                let mut exclude = t.excluded_models.clone();
                exclude.push(model.clone());
                cmds.push(Command::SelectModel {
                    task_id: t.id.clone(),
                    attempt: t.attempts_total + 1,
                    exclude,
                });
            }
            continue;
        }
        *granted_slots.entry(model.clone()).or_default() += 1;
        granted_ram += need;
        granted.push(t);
        if memo.head_reservation.as_deref() == Some(&t.id) {
            memo.head_reservation = None;
        }
        memo.skipped_ticks.remove(&t.id);
        cmds.push(Command::DispatchTask {
            task_id: t.id.clone(),
            base_commit: state.integration_head.clone(),
            grants: serde_json::json!({
                "endpoint": model,
                "endpoint_slot": 1,
                "ram_mb": need,
                "locks": t.locks,
            }),
        });
    }
    cmds
}

/// No task can make progress: nothing active, nothing dispatchable now or later, but some tasks
/// are not terminal (they are `needs_human`, or `blocked` behind one). Spec 8.9 failure isolation.
pub fn stuck(state: &State) -> bool {
    let any_open = state.tasks.values().any(|t| !t.status.is_terminal());
    let any_progress = state.tasks.values().any(|t| {
        t.is_active()
            || matches!(t.status, TaskStatus::Ready | TaskStatus::Pending)
                && !depends_on_needs_human(state, t)
    });
    any_open && !any_progress
}

fn depends_on_needs_human(state: &State, t: &TaskState) -> bool {
    let mut stack: Vec<&str> = t.depends_on.iter().map(|s| s.as_str()).collect();
    let mut seen = std::collections::BTreeSet::new();
    while let Some(d) = stack.pop() {
        if !seen.insert(d) {
            continue;
        }
        if let Some(u) = state.tasks.get(d) {
            if matches!(
                u.status,
                TaskStatus::NeedsHuman | TaskStatus::Abandoned | TaskStatus::Blocked
            ) {
                return true;
            }
            stack.extend(u.depends_on.iter().map(|s| s.as_str()));
        }
    }
    false
}

/// Transitive dependents of `id` (used by integration reset, spec 8.7 step 4).
pub fn transitive_dependents(state: &State, id: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut frontier = vec![id.to_string()];
    while let Some(cur) = frontier.pop() {
        for t in state.tasks.values() {
            if t.depends_on.contains(&cur) && !out.contains(&t.id) {
                out.push(t.id.clone());
                frontier.push(t.id.clone());
            }
        }
    }
    out.sort();
    out
}

/// propagate `blocked` to dependents of needs_human/abandoned; restore when dep returns.
pub fn propagate_blocked(state: &mut State) {
    loop {
        let statuses: BTreeMap<String, TaskStatus> = state
            .tasks
            .iter()
            .map(|(k, v)| (k.clone(), v.status))
            .collect();
        let bad = |d: &String| {
            matches!(
                statuses.get(d),
                Some(TaskStatus::NeedsHuman | TaskStatus::Abandoned | TaskStatus::Blocked)
            )
        };
        let mut changed = false;
        for t in state.tasks.values_mut() {
            if t.status.is_terminal() || t.is_active() {
                continue;
            }
            let dep_bad = t.depends_on.iter().any(bad);
            if dep_bad && matches!(t.status, TaskStatus::Pending | TaskStatus::Ready) {
                t.status = TaskStatus::Blocked;
                changed = true;
            } else if !dep_bad && t.status == TaskStatus::Blocked {
                let dep_ok = t
                    .depends_on
                    .iter()
                    .all(|d| statuses.get(d) == Some(&TaskStatus::Done));
                t.status = if dep_ok {
                    TaskStatus::Ready
                } else {
                    TaskStatus::Pending
                };
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

/// `pending` tasks whose dependencies are all `done` become `ready`.
pub fn promote_ready(state: &mut State) {
    let done: std::collections::BTreeSet<String> = state
        .tasks
        .values()
        .filter(|t| t.status == TaskStatus::Done)
        .map(|t| t.id.clone())
        .collect();
    for t in state.tasks.values_mut() {
        if t.status == TaskStatus::Pending && t.depends_on.iter().all(|d| done.contains(d)) {
            t.status = TaskStatus::Ready;
        }
    }
}
