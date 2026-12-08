//! Invariant checker over a run's event log (NOX spec 8.12), pure: folds the log through `step`
//! and checks, at each event, the invariants that the log alone can show.
//!
//! - I1: the integration head only moves by a merge whose latest checks for that attempt passed;
//!   every `CheckpointPassed` names an integration head (since the last reset) at or after the
//!   merge of every task it vouches for (a checkpoint may verify a head that later merges passed).
//! - I2: no `TaskDispatched` while a dependency is not `done`.
//! - I3: no task becomes active (dispatch, grant, locks) while a conflicting task is active (8.2).
//! - I5: a grant keeps active grants ≤ cap and ≤ the endpoint's slots, and its `ram_mb` fits:
//!   `available_ram − ram_mb ≥ min_free_ram_mb` (8.3 ledger); its endpoint is not held at the
//!   grant's timestamp (open circuit, backoff, rpm/tpm bucket, daily cap).
//! - I4: merges are serial: each `MergeSucceeded.old_head` is the previous head (or reset target).
//! - I8: right after `IntegrationReset`, no `done` task depends on a non-`done` task.
//! - I9: folding the log twice gives the same states and commands.
//! - plus: no `InvariantViolation` recorded in, or raised while folding, the log.
//!
//! I10 (no leaked worktrees/branches) needs the filesystem and lives in the runtime; I12 (same tree
//! after a crash at any event boundary) is a scenario test.

use crate::schedule::conflicts;
use crate::state::State;
use crate::step::step;
use nox_protocol::{Command, Event, EventPayload, TaskStatus};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Violation {
    pub invariant: &'static str,
    pub seq: u64,
    pub detail: String,
}

impl std::fmt::Display for Violation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} at #{}: {}", self.invariant, self.seq, self.detail)
    }
}

fn not_done_deps(s: &State, id: &str) -> Vec<String> {
    s.tasks
        .get(id)
        .map(|t| {
            t.depends_on
                .iter()
                .filter(|d| {
                    s.tasks
                        .get(*d)
                        .map(|u| u.status != TaskStatus::Done)
                        .unwrap_or(false)
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

/// Check `events` folded from `initial` (a fresh `State` carrying the run's core config).
pub fn check(initial: &State, events: &[Event]) -> Vec<Violation> {
    let mut v = Vec::new();
    let mut add = |inv: &'static str, seq: u64, detail: String| {
        v.push(Violation {
            invariant: inv,
            seq,
            detail,
        })
    };
    let mut s = initial.clone();
    let mut head: Option<String> = None;
    // integration heads since the last reset, with the task whose merge produced each
    let mut heads: Vec<(String, Option<String>)> = Vec::new();
    let mut last_checks: BTreeMap<(String, u32), bool> = BTreeMap::new();
    let mut reported: BTreeSet<(String, String)> = BTreeSet::new();
    let mut all_cmds: Vec<Vec<Command>> = Vec::with_capacity(events.len());
    for e in events {
        let task = e.task_id.clone().unwrap_or_default();
        let joins_active = matches!(
            e.payload,
            EventPayload::TaskDispatched { .. }
                | EventPayload::GrantIssued { .. }
                | EventPayload::LockAcquired { .. }
        );
        if let (true, Some(t)) = (joins_active, s.tasks.get(&task)) {
            for u in s.tasks.values().filter(|u| u.id != task && u.is_active()) {
                if conflicts(t, u, s.config.read_write_overlap_serialize)
                    && reported.insert((
                        t.id.clone().min(u.id.clone()),
                        t.id.clone().max(u.id.clone()),
                    ))
                {
                    add(
                        "I3",
                        e.seq,
                        format!("{} and {} active together", t.id, u.id),
                    );
                }
            }
        }
        match &e.payload {
            EventPayload::TaskDispatched { .. } => {
                let missing = not_done_deps(&s, &task);
                if !missing.is_empty() {
                    add(
                        "I2",
                        e.seq,
                        format!("{task} dispatched before {}", missing.join(", ")),
                    );
                }
            }
            EventPayload::GrantIssued { resources, .. } => {
                let endpoint = resources
                    .get("endpoint")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let ram = resources
                    .get("ram_mb")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                let cap = s
                    .config
                    .max_parallel_agents
                    .min(s.run.dynamic_cap.max(1))
                    .max(1) as usize;
                let active = s.tasks.values().filter(|t| t.granted).count();
                if active + 1 > cap {
                    add(
                        "I5",
                        e.seq,
                        format!("{task} granted with {active} grant(s) active, cap {cap}"),
                    );
                }
                let slots = s.config.endpoint_slots.get(endpoint).copied().unwrap_or(1) as usize;
                let on_endpoint = crate::ledger::active_grants(&s, endpoint);
                if on_endpoint + 1 > slots {
                    add(
                        "I5",
                        e.seq,
                        format!("{task} granted on {endpoint} with {on_endpoint} of {slots} slot(s) in use"),
                    );
                }
                if let Some(h) = crate::capacity::ts_ms(&e.ts)
                    .and_then(|now| crate::capacity::hold(&s, endpoint, now, 0))
                {
                    add(
                        "I5",
                        e.seq,
                        format!("{task} granted on {endpoint} while held: {}", h.name()),
                    );
                }
                if !crate::ledger::ram_fits(&s, 0, ram) {
                    add(
                        "I5",
                        e.seq,
                        format!(
                            "{task} granted {ram} MB with {} MB available, floor {} MB",
                            crate::ledger::available_ram(&s),
                            s.config.min_free_ram_mb
                        ),
                    );
                }
            }
            EventPayload::LockAcquired { .. } => {}
            EventPayload::ChecksFinished { all_passed, .. } => {
                if let Some(a) = e.attempt {
                    last_checks.insert((task.clone(), a), *all_passed);
                }
            }
            EventPayload::MergeSucceeded { old_head, .. } => {
                if let Some(h) = &head {
                    if h != old_head {
                        add(
                            "I4",
                            e.seq,
                            format!("{task} merged onto {old_head}, head was {h}"),
                        );
                    }
                }
                let passed = e
                    .attempt
                    .and_then(|a| last_checks.get(&(task.clone(), a)).copied());
                if passed != Some(true) {
                    add(
                        "I1",
                        e.seq,
                        format!(
                            "{task} attempt {:?} merged with checks {}",
                            e.attempt,
                            match passed {
                                Some(false) => "red",
                                _ => "missing",
                            }
                        ),
                    );
                }
            }
            EventPayload::CheckpointPassed {
                commit,
                merged_task_ids,
            } => match heads.iter().position(|(h, _)| h == commit) {
                None => add(
                    "I1",
                    e.seq,
                    format!("checkpoint passed {commit}, never an integration head"),
                ),
                Some(i) => {
                    let later: Vec<&String> = merged_task_ids
                        .iter()
                        .filter(|t| !heads[..=i].iter().any(|(_, m)| m.as_deref() == Some(t)))
                        .collect();
                    if !later.is_empty() {
                        add(
                            "I1",
                            e.seq,
                            format!(
                                "checkpoint of {commit} vouches for {:?} not merged by then",
                                later
                            ),
                        );
                    }
                }
            },
            EventPayload::InvariantViolation {
                machine,
                from,
                event,
                detail,
            } => add(
                "reducer",
                e.seq,
                format!("recorded {machine} {from} {event} {detail}"),
            ),
            _ => {}
        }

        let (ns, cmds) = step(&s, e);
        for c in &cmds {
            if let Command::Notify { message, .. } = c {
                if message.starts_with("InvariantViolation") {
                    add("reducer", e.seq, message.clone());
                }
            }
        }
        all_cmds.push(cmds);
        s = ns;

        match &e.payload {
            EventPayload::IntegrationProvisioned { base_commit, .. } => {
                head = Some(base_commit.clone());
                heads = vec![(base_commit.clone(), None)];
            }
            EventPayload::StubsCommitted { commit, .. } => {
                head = Some(commit.clone());
                heads.push((commit.clone(), None));
            }
            EventPayload::MergeSucceeded { new_head, .. } => {
                head = Some(new_head.clone());
                heads.push((new_head.clone(), Some(task.clone())));
            }
            EventPayload::IntegrationReset { to_commit, .. } => {
                head = Some(to_commit.clone());
                if let Some(i) = heads.iter().position(|(h, _)| h == to_commit) {
                    heads.truncate(i + 1);
                }
                for t in s.tasks.values().filter(|t| t.status == TaskStatus::Done) {
                    let missing = not_done_deps(&s, &t.id);
                    if !missing.is_empty() {
                        add(
                            "I8",
                            e.seq,
                            format!("{} done but depends on {}", t.id, missing.join(", ")),
                        );
                    }
                }
            }
            _ => {}
        }
    }

    let mut again = initial.clone();
    for (e, first) in events.iter().zip(&all_cmds) {
        let (ns, cmds) = step(&again, e);
        if &cmds != first {
            add("I9", e.seq, "replay produced different commands".into());
            break;
        }
        again = ns;
    }
    if again != s {
        add(
            "I9",
            events.last().map(|e| e.seq).unwrap_or(0),
            "replay produced a different state".into(),
        );
    }
    v
}
