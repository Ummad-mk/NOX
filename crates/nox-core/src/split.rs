//! Splitting a task (ladder R4, NOX spec 2.11.3). Pure: what a valid split looks like, how the
//! planner's cards are completed, and the plan that results. The reducer applies the same rewiring
//! to the run state (`TaskSplit`), so the plan that gets linted is the plan that will run.

use crate::design::{LintError, Severity};
use crate::globs::glob_match;
use nox_protocol::{Plan, TaskCard, TaskGroup};

/// Bounds on a split.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SplitLimits {
    pub min_children: usize,
    pub max_children: usize,
    /// deepest allowed child id (`limits.max_split_depth`): `T7.1` is depth 1, `T7.1.1` depth 2
    pub max_depth: u32,
}

impl Default for SplitLimits {
    fn default() -> Self {
        Self {
            min_children: 2,
            max_children: 4,
            max_depth: 2,
        }
    }
}

/// How many times a task has been split: the dots in its id.
pub fn depth_of(id: &str) -> u32 {
    id.matches('.').count() as u32
}

/// `T7.1` is a child of `T7`; `T7.1.1` is not (it is a child of `T7.1`).
pub fn is_child_of(parent: &str, id: &str) -> bool {
    id.strip_prefix(parent)
        .and_then(|rest| rest.strip_prefix('.'))
        .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

/// The parent a child id names (`T7.2` → `T7`).
pub fn parent_of(id: &str) -> Option<&str> {
    id.rsplit_once('.').map(|(p, _)| p)
}

fn union(a: &[String], b: &[String]) -> Vec<String> {
    let mut out = a.to_vec();
    for x in b {
        if !out.contains(x) {
            out.push(x.clone());
        }
    }
    out
}

/// Complete the planner's cards from the parent: a child with no sibling to wait for starts where
/// the parent would have (its `depends_on`), and every child keeps the parent's conflicts and
/// locks, so the split never lets two tasks run together that the parent kept apart.
pub fn complete(parent: &TaskCard, children: Vec<TaskCard>) -> Vec<TaskCard> {
    let ids: Vec<String> = children.iter().map(|c| c.id.clone()).collect();
    children
        .into_iter()
        .map(|mut c| {
            if !c.depends_on.iter().any(|d| ids.contains(d)) {
                c.depends_on = union(&c.depends_on, &parent.depends_on);
            }
            c.conflicts_with = union(&c.conflicts_with, &parent.conflicts_with);
            c.locks = union(&c.locks, &parent.locks);
            c
        })
        .collect()
}

fn err(code: &str, ids: &[&str], message: String) -> LintError {
    LintError {
        code: code.into(),
        severity: Severity::Error,
        task_ids: ids.iter().map(|s| s.to_string()).collect(),
        message,
    }
}

/// Rules for the children alone (S1 to S6); the patched plan goes through `plan::lint` after.
pub fn check(parent: &TaskCard, children: &[TaskCard], limits: &SplitLimits) -> Vec<LintError> {
    let mut errs = Vec::new();
    let pid = parent.id.as_str();
    // S1 how many
    if children.len() < limits.min_children || children.len() > limits.max_children {
        errs.push(err(
            "S1",
            &[pid],
            format!(
                "a split gives {} to {} children, got {}",
                limits.min_children,
                limits.max_children,
                children.len()
            ),
        ));
    }
    for c in children {
        let cid = c.id.as_str();
        // S2 ids and depth
        if !is_child_of(pid, cid) {
            errs.push(err(
                "S2",
                &[cid],
                format!("child id `{cid}` must be `{pid}.<n>` (n a number)"),
            ));
        } else if depth_of(cid) > limits.max_depth {
            errs.push(err(
                "S2",
                &[cid],
                format!(
                    "`{cid}` is split {} times, more than limits.max_split_depth {}",
                    depth_of(cid),
                    limits.max_depth
                ),
            ));
        }
        // S3 a child writes only what the parent could write
        for w in &c.files_write {
            if !parent
                .files_write
                .iter()
                .any(|pw| pw == w || glob_match(pw, w))
            {
                errs.push(err(
                    "S3",
                    &[cid],
                    format!(
                        "`{cid}` writes `{w}`, outside what `{pid}` could write: {}",
                        parent.files_write.join(", ")
                    ),
                ));
            }
        }
        // S5 contracts come from the parent
        for k in &c.contracts {
            if !parent.contracts.contains(k) {
                errs.push(err(
                    "S5",
                    &[cid],
                    format!("`{cid}` lists contract `{k}`, which `{pid}` does not"),
                ));
            }
        }
        // S6 a child waits only for its siblings or for what the parent waited for
        for d in &c.depends_on {
            let sibling = children.iter().any(|o| &o.id == d && o.id != c.id);
            if !sibling && !parent.depends_on.contains(d) {
                errs.push(err(
                    "S6",
                    &[cid],
                    format!("`{cid}` depends on `{d}`: only siblings or `{pid}`'s own dependencies are allowed"),
                ));
            }
        }
    }
    // S4 every plain path the parent wrote has a child that writes it
    for pw in parent
        .files_write
        .iter()
        .filter(|w| !w.contains(['*', '?']))
    {
        let covered = children
            .iter()
            .any(|c| c.files_write.iter().any(|w| w == pw || glob_match(w, pw)));
        if !covered {
            errs.push(err(
                "S4",
                &[pid],
                format!("no child writes `{pw}`, which `{pid}` wrote"),
            ));
        }
    }
    errs
}

/// The groups after `parent` was split: each group that listed it lists `children` instead, in its
/// place. A group is complete when all its tasks are done, so a superseded parent must not stay.
pub fn swap_in_groups(groups: &mut [TaskGroup], parent: &str, children: &[String]) {
    for g in groups {
        if let Some(i) = g.task_ids.iter().position(|t| t == parent) {
            g.task_ids.remove(i);
            for c in children.iter().rev() {
                if !g.task_ids.contains(c) {
                    g.task_ids.insert(i, c.clone());
                }
            }
        }
    }
}

/// `plan` with `parent` replaced by `children`: they take its place in its group, and whatever
/// depended on it (or conflicted with it) now refers to all of them.
pub fn patched(plan: &Plan, parent: &str, children: &[TaskCard]) -> Plan {
    let ids: Vec<String> = children.iter().map(|c| c.id.clone()).collect();
    let swap = |list: &[String]| -> Vec<String> {
        let mut out = Vec::new();
        for x in list {
            if x == parent {
                for c in &ids {
                    if !out.contains(c) {
                        out.push(c.clone());
                    }
                }
            } else if !out.contains(x) {
                out.push(x.clone());
            }
        }
        out
    };
    let mut tasks: Vec<TaskCard> = plan
        .tasks
        .iter()
        .filter(|t| t.id != parent)
        .map(|t| {
            let mut t = t.clone();
            t.depends_on = swap(&t.depends_on);
            t.conflicts_with = swap(&t.conflicts_with);
            t
        })
        .collect();
    tasks.extend(children.iter().cloned());
    let groups = plan
        .groups
        .iter()
        .map(|g| {
            let mut g = g.clone();
            g.task_ids = swap(&g.task_ids);
            g
        })
        .collect();
    Plan {
        plan_version: plan.plan_version,
        design_version: plan.design_version,
        tasks,
        groups,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nox_protocol::{TaskGroup, TaskKind};

    fn card(id: &str, writes: &[&str], deps: &[&str]) -> TaskCard {
        TaskCard {
            id: id.into(),
            title: id.into(),
            kind: TaskKind::Implement,
            component: "c".into(),
            goal: "g".into(),
            depends_on: deps.iter().map(|s| s.to_string()).collect(),
            conflicts_with: vec![],
            files_write: writes.iter().map(|s| s.to_string()).collect(),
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

    fn codes(e: &[LintError]) -> Vec<String> {
        e.iter().map(|e| e.code.clone()).collect()
    }

    #[test]
    fn child_ids_name_their_parent_and_their_depth() {
        assert!(is_child_of("T7", "T7.1") && is_child_of("T7.1", "T7.1.2"));
        assert!(!is_child_of("T7", "T7.1.1"), "a grandchild is not a child");
        assert!(
            !is_child_of("T7", "T70.1") && !is_child_of("T7", "T7.") && !is_child_of("T7", "T7.x")
        );
        assert_eq!(parent_of("T7.1.2"), Some("T7.1"));
        assert_eq!(parent_of("T7"), None);
        assert_eq!(
            (depth_of("T7"), depth_of("T7.1"), depth_of("T7.1.1")),
            (0, 1, 2)
        );
    }

    #[test]
    fn a_good_split_has_no_errors() {
        let parent = card("T3", &["src/a.py", "src/b.py"], &["T1"]);
        let kids = complete(
            &parent,
            vec![
                card("T3.1", &["src/a.py"], &[]),
                card("T3.2", &["src/b.py"], &["T3.1"]),
            ],
        );
        assert!(check(&parent, &kids, &SplitLimits::default()).is_empty());
    }

    #[test]
    fn every_rule_has_a_failing_case() {
        let mut parent = card("T3", &["src/a.py", "src/b.py"], &["T1"]);
        parent.contracts = vec!["C1".into()];
        let lim = SplitLimits::default();
        let has = |kids: Vec<TaskCard>, code: &str| {
            codes(&check(&parent, &kids, &lim))
                .iter()
                .any(|c| c == code)
        };
        let a = card("T3.1", &["src/a.py"], &[]);
        let b = card("T3.2", &["src/b.py"], &[]);
        assert!(has(vec![a.clone()], "S1"), "one child");
        assert!(
            has(
                vec![
                    a.clone(),
                    b.clone(),
                    card("T3.3", &[], &[]),
                    card("T3.4", &[], &[]),
                    card("T3.5", &[], &[])
                ],
                "S1"
            ),
            "five"
        );
        assert!(
            has(vec![a.clone(), card("T4.1", &["src/b.py"], &[])], "S2"),
            "wrong parent"
        );
        assert!(
            has(vec![a.clone(), card("T3.1.1.1", &["src/b.py"], &[])], "S2"),
            "too deep"
        );
        assert!(
            has(
                vec![a.clone(), card("T3.2", &["src/b.py", "src/c.py"], &[])],
                "S3"
            ),
            "outside the write set"
        );
        let mut c = b.clone();
        c.contracts = vec!["C9".into()];
        assert!(has(vec![a.clone(), c], "S5"), "unknown contract");
        assert!(
            has(vec![a.clone(), card("T3.2", &["src/b.py"], &["T9"])], "S6"),
            "foreign dependency"
        );
        assert!(
            has(vec![a.clone(), card("T3.2", &["src/other.py"], &[])], "S4"),
            "src/b.py uncovered"
        );
        // a parent glob is not enumerated, so no coverage is demanded for it
        let glob_parent = card("T3", &["src/**"], &[]);
        let kids = vec![
            card("T3.1", &["src/x/*.py"], &[]),
            card("T3.2", &["src/y/*.py"], &[]),
        ];
        assert!(check(&glob_parent, &kids, &lim).is_empty());
    }

    #[test]
    fn complete_hands_the_parents_waiting_conflicts_and_locks_to_the_children() {
        let mut parent = card("T3", &["a", "b"], &["T1", "T2"]);
        parent.conflicts_with = vec!["T9".into()];
        parent.locks = vec!["port:8000".into()];
        let kids = complete(
            &parent,
            vec![card("T3.1", &["a"], &[]), card("T3.2", &["b"], &["T3.1"])],
        );
        assert_eq!(
            kids[0].depends_on,
            ["T1", "T2"],
            "no sibling to wait for: starts as the parent would"
        );
        assert_eq!(
            kids[1].depends_on,
            ["T3.1"],
            "waits for its sibling, which waits for the rest"
        );
        for k in &kids {
            assert_eq!(k.conflicts_with, ["T9"]);
            assert_eq!(k.locks, ["port:8000"]);
        }
    }

    #[test]
    fn swap_in_groups_puts_the_children_where_the_parent_was() {
        let group = |id: &str, tasks: &[&str]| TaskGroup {
            id: id.into(),
            name: id.into(),
            task_ids: tasks.iter().map(|s| s.to_string()).collect(),
            integration_checks: vec![],
        };
        let mut groups = vec![group("G1", &["T1", "T3", "T4"]), group("G2", &["T5"])];
        swap_in_groups(&mut groups, "T3", &["T3.1".to_string(), "T3.2".to_string()]);
        assert_eq!(groups[0].task_ids, ["T1", "T3.1", "T3.2", "T4"]);
        assert_eq!(
            groups[1].task_ids,
            ["T5"],
            "a group without the parent is left alone"
        );
        // twice is harmless
        swap_in_groups(&mut groups, "T3", &["T3.1".to_string(), "T3.2".to_string()]);
        assert_eq!(groups[0].task_ids, ["T1", "T3.1", "T3.2", "T4"]);
    }

    #[test]
    fn patched_replaces_the_parent_and_repoints_what_depended_on_it() {
        let t1 = card("T1", &["x"], &[]);
        let parent = card("T3", &["a", "b"], &["T1"]);
        let mut t4 = card("T4", &["y"], &["T3", "T1"]);
        t4.conflicts_with = vec!["T3".into()];
        let plan = Plan {
            plan_version: 1,
            design_version: 1,
            tasks: vec![t1, parent.clone(), t4],
            groups: vec![TaskGroup {
                id: "G1".into(),
                name: "g".into(),
                task_ids: vec!["T1".into(), "T3".into(), "T4".into()],
                integration_checks: vec![],
            }],
        };
        let kids = complete(
            &parent,
            vec![card("T3.1", &["a"], &[]), card("T3.2", &["b"], &["T3.1"])],
        );
        let p = patched(&plan, "T3", &kids);
        let ids: Vec<&str> = p.tasks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["T1", "T4", "T3.1", "T3.2"]);
        let t4 = p.tasks.iter().find(|t| t.id == "T4").unwrap();
        assert_eq!(t4.depends_on, ["T3.1", "T3.2", "T1"]);
        assert_eq!(t4.conflicts_with, ["T3.1", "T3.2"]);
        assert_eq!(p.groups[0].task_ids, ["T1", "T3.1", "T3.2", "T4"]);
    }
}
