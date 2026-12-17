//! Replanning the run (ladder R6, NOX spec 2.11.3). Pure: what a replan reply may look like and
//! the plan that results. The reducer applies the same swap to the run state (`ReplanApplied`), so
//! the plan that gets linted is the plan that will run.
//!
//! Frozen tasks are the ones already `done`: a replan cannot touch them. Everything else that is
//! not finished is replaced by the reply's tasks, which carry new ids.

use crate::design::{LintError, Severity};
use nox_protocol::{Plan, ReplanReply, TaskCard, TaskGroup};
use std::collections::BTreeSet;

/// `T<digits>`: the id of a task the planner makes up in a replan (children of a split carry a
/// dot and are not new ids).
pub fn is_task_id(id: &str) -> bool {
    id.strip_prefix('T')
        .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

/// The number after the leading `T` of every id (`T7.2` counts as 7): the next free id is one
/// above the largest.
pub fn next_id_number<'a>(ids: impl IntoIterator<Item = &'a str>) -> u64 {
    ids.into_iter()
        .filter_map(|id| {
            let digits: String = id
                .strip_prefix('T')?
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            digits.parse::<u64>().ok()
        })
        .max()
        .map_or(1, |n| n + 1)
}

fn err(code: &str, ids: &[&str], message: String) -> LintError {
    LintError {
        code: code.into(),
        severity: Severity::Error,
        task_ids: ids.iter().map(|s| s.to_string()).collect(),
        message,
    }
}

/// Rules for the reply alone (R1 to R4); the merged plan goes through `plan::lint` after.
/// `existing` is every task id the run has ever had; `frozen` the ids of the done tasks.
pub fn check(
    reply: &ReplanReply,
    existing: &BTreeSet<String>,
    frozen: &BTreeSet<String>,
) -> Vec<LintError> {
    let mut errs = Vec::new();
    // R1 something to run
    if reply.tasks.is_empty() {
        errs.push(err("R1", &[], "a replan needs at least one task".into()));
    }
    let new: BTreeSet<&str> = reply.tasks.iter().map(|t| t.id.as_str()).collect();
    for t in &reply.tasks {
        let id = t.id.as_str();
        // R2 new ids, in the `T<n>` shape
        if !is_task_id(id) {
            errs.push(err(
                "R2",
                &[id],
                format!("`{id}` is not a task id of the form `T<n>`"),
            ));
        } else if existing.contains(id) {
            errs.push(err(
                "R2",
                &[id],
                format!("`{id}` already exists in this run: a replan uses new ids"),
            ));
        }
        // R3 a task waits for finished work or for another new task, never for what is replaced
        for d in &t.depends_on {
            if !frozen.contains(d) && !new.contains(d.as_str()) {
                errs.push(err(
                    "R3",
                    &[id],
                    format!("`{id}` depends on `{d}`, which is neither finished nor a new task"),
                ));
            }
        }
        for c in &t.conflicts_with {
            if !frozen.contains(c) && !new.contains(c.as_str()) {
                errs.push(err(
                    "R3",
                    &[id],
                    format!(
                        "`{id}` conflicts with `{c}`, which is neither finished nor a new task"
                    ),
                ));
            }
        }
    }
    // R4 every new task is in one group of the reply, and the reply lists nothing else
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for g in &reply.groups {
        for t in &g.task_ids {
            if !new.contains(t.as_str()) {
                errs.push(err(
                    "R4",
                    &[t],
                    format!("group `{}` lists `{t}`, which is not a new task", g.id),
                ));
            } else if !seen.insert(t.as_str()) {
                errs.push(err("R4", &[t], format!("`{t}` is in more than one group")));
            }
        }
    }
    for t in &reply.tasks {
        if !seen.contains(t.id.as_str()) {
            errs.push(err("R4", &[&t.id], format!("`{}` is in no group", t.id)));
        }
    }
    errs
}

/// The group each new task belongs to, from the reply (for `TaskCreated`).
pub fn group_of<'a>(reply: &'a ReplanReply, task: &str) -> Option<&'a str> {
    reply
        .groups
        .iter()
        .find(|g| g.task_ids.iter().any(|t| t == task))
        .map(|g| g.id.as_str())
}

/// `added` joined to `groups`: a group id that exists takes the new tasks (and any check it does
/// not have yet), a new id becomes a group.
pub fn add_groups(groups: &mut Vec<TaskGroup>, added: &[TaskGroup]) {
    for rg in added {
        match groups.iter_mut().find(|g| g.id == rg.id) {
            Some(g) => {
                for t in &rg.task_ids {
                    if !g.task_ids.contains(t) {
                        g.task_ids.push(t.clone());
                    }
                }
                for c in &rg.integration_checks {
                    if !g.integration_checks.iter().any(|x| x.id() == c.id()) {
                        g.integration_checks.push(c.clone());
                    }
                }
            }
            None => groups.push(rg.clone()),
        }
    }
}

/// The plan after the replan: the frozen tasks (cards unchanged), then the new ones; the groups of
/// the run reduced to their frozen tasks, then the reply's groups added (a group id that exists
/// takes the new tasks and keeps its integration checks).
pub fn merged(current: &Plan, frozen: &BTreeSet<String>, reply: &ReplanReply) -> Plan {
    let mut tasks: Vec<TaskCard> = current
        .tasks
        .iter()
        .filter(|t| frozen.contains(&t.id))
        .cloned()
        .collect();
    tasks.extend(reply.tasks.iter().cloned());
    let mut groups: Vec<TaskGroup> = current
        .groups
        .iter()
        .map(|g| {
            let mut g = g.clone();
            g.task_ids.retain(|t| frozen.contains(t));
            g
        })
        .collect();
    add_groups(&mut groups, &reply.groups);
    Plan {
        plan_version: current.plan_version,
        design_version: current.design_version,
        tasks,
        groups,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nox_protocol::TaskKind;

    fn card(id: &str, deps: &[&str]) -> TaskCard {
        TaskCard {
            id: id.into(),
            title: id.into(),
            kind: TaskKind::Implement,
            component: "c".into(),
            goal: "g".into(),
            depends_on: deps.iter().map(|s| s.to_string()).collect(),
            conflicts_with: vec![],
            files_write: vec![format!("{id}.txt")],
            files_read: vec![],
            contracts: vec![],
            locks: vec![],
            steps: vec![],
            boundaries: vec![],
            hints: vec![],
            examples: vec![],
            pitfalls: vec![],
            checks: vec![],
            difficulty: 2,
            est_context_tokens: 100,
            subagent: None,
            skills: vec![],
        }
    }

    fn group(id: &str, tasks: &[&str]) -> TaskGroup {
        TaskGroup {
            id: id.into(),
            name: id.into(),
            task_ids: tasks.iter().map(|s| s.to_string()).collect(),
            integration_checks: vec![],
        }
    }

    fn set(ids: &[&str]) -> BTreeSet<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    fn codes(e: &[LintError]) -> Vec<String> {
        e.iter().map(|e| e.code.clone()).collect()
    }

    #[test]
    fn ids_are_numbers_and_the_next_one_is_above_every_existing_one() {
        assert!(is_task_id("T7") && is_task_id("T12"));
        assert!(!is_task_id("T") && !is_task_id("T7.1") && !is_task_id("7") && !is_task_id("Tx"));
        assert_eq!(next_id_number(["T1", "T3", "T2"]), 4);
        assert_eq!(
            next_id_number(["T7.2", "T3"]),
            8,
            "a child counts as its parent"
        );
        assert_eq!(next_id_number([]), 1);
    }

    #[test]
    fn a_good_reply_has_no_errors() {
        let reply = ReplanReply {
            tasks: vec![card("T10", &["T1"]), card("T11", &["T10"])],
            groups: vec![group("G1", &["T10", "T11"])],
        };
        assert!(check(&reply, &set(&["T1", "T2", "T3"]), &set(&["T1"])).is_empty());
    }

    #[test]
    fn every_rule_has_a_failing_case() {
        let existing = set(&["T1", "T2", "T3"]);
        let frozen = set(&["T1"]);
        let has = |reply: ReplanReply, code: &str| {
            codes(&check(&reply, &existing, &frozen))
                .iter()
                .any(|c| c == code)
        };
        let ok_group = |ids: &[&str]| vec![group("G1", ids)];
        assert!(has(
            ReplanReply {
                tasks: vec![],
                groups: vec![]
            },
            "R1"
        ));
        // R2: an old id, and a made-up shape
        assert!(has(
            ReplanReply {
                tasks: vec![card("T2", &[])],
                groups: ok_group(&["T2"])
            },
            "R2"
        ));
        assert!(has(
            ReplanReply {
                tasks: vec![card("T10.1", &[])],
                groups: ok_group(&["T10.1"])
            },
            "R2"
        ));
        // R3: waits for a task the replan replaces
        assert!(has(
            ReplanReply {
                tasks: vec![card("T10", &["T2"])],
                groups: ok_group(&["T10"])
            },
            "R3"
        ));
        let mut c = card("T10", &[]);
        c.conflicts_with = vec!["T3".into()];
        assert!(has(
            ReplanReply {
                tasks: vec![c],
                groups: ok_group(&["T10"])
            },
            "R3"
        ));
        // R4: in no group, in two, or a group listing an old task
        assert!(has(
            ReplanReply {
                tasks: vec![card("T10", &[])],
                groups: vec![]
            },
            "R4"
        ));
        assert!(has(
            ReplanReply {
                tasks: vec![card("T10", &[])],
                groups: vec![group("G1", &["T10"]), group("G2", &["T10"])]
            },
            "R4"
        ));
        assert!(has(
            ReplanReply {
                tasks: vec![card("T10", &[])],
                groups: ok_group(&["T10", "T2"])
            },
            "R4"
        ));
    }

    #[test]
    fn merged_keeps_the_frozen_tasks_and_adds_the_new_ones_to_their_groups() {
        let mut checked = group("G1", &["T1", "T2", "T3"]);
        checked.integration_checks = vec![nox_protocol::Check::FileExists {
            id: "G1-int".into(),
            tier: nox_protocol::OracleTier::O1,
            path: "x".into(),
        }];
        let current = Plan {
            plan_version: 1,
            design_version: 1,
            tasks: vec![card("T1", &[]), card("T2", &["T1"]), card("T3", &["T2"])],
            groups: vec![checked, group("G2", &["T4"])],
        };
        let reply = ReplanReply {
            tasks: vec![card("T10", &["T1"]), card("T11", &["T10"])],
            groups: vec![group("G1", &["T10"]), group("G3", &["T11"])],
        };
        let p = merged(&current, &set(&["T1"]), &reply);
        let ids: Vec<&str> = p.tasks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["T1", "T10", "T11"]);
        assert_eq!(
            p.groups[0].task_ids,
            ["T1", "T10"],
            "old tasks gone, the new one added"
        );
        assert_eq!(
            p.groups[0].integration_checks.len(),
            1,
            "the group keeps its checks"
        );
        assert_eq!(
            p.groups[1].task_ids,
            Vec::<String>::new(),
            "G2 had only replaced tasks"
        );
        assert_eq!(p.groups[2].id, "G3");
        assert_eq!(group_of(&reply, "T11"), Some("G3"));
    }
}
