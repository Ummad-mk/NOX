//! Ladder R4 in the reducer and the ladder: a split request parks the task, `TaskSplit` swaps the
//! parent for its children everywhere, and the ladder asks for a split until the id is too deep.

use nox_core::ladder::for_task;
use nox_core::state::{CoreConfig, State, TaskState};
use nox_core::step::{next_split_request_id, step};
use nox_protocol::*;
use serde_json::json;

fn ev(seq: u64, task: Option<&str>, payload: EventPayload) -> Event {
    Event {
        seq,
        v: 1,
        run_id: 1,
        ts: "2026-12-16T00:00:00.000Z".into(),
        task_id: task.map(String::from),
        attempt: None,
        candidate: None,
        payload,
    }
}

fn card(id: &str, deps: &[&str]) -> TaskCard {
    TaskCard {
        id: id.into(),
        title: id.into(),
        kind: TaskKind::Implement,
        component: "c".into(),
        goal: "g".into(),
        depends_on: deps.iter().map(|d| d.to_string()).collect(),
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

fn task(id: &str, deps: &[&str], status: TaskStatus) -> TaskState {
    let mut t = TaskState::from_card(&card(id, deps), "G1", 1);
    t.status = status;
    t
}

fn running(tasks: Vec<TaskState>) -> State {
    let mut s = State::new(1);
    s.run.status = RunStatus::Running;
    for t in tasks {
        s.tasks.insert(t.id.clone(), t);
    }
    s
}

fn split_request(seq: u64, task: &str, id: &str) -> Event {
    ev(
        seq,
        Some(task),
        EventPayload::PlanRequested {
            request_id: id.into(),
            prompt_artifact: None,
            planner_kind: PlannerKind::Split,
            prompt_version: None,
        },
    )
}

#[test]
fn a_split_request_parks_the_task_and_the_run_carries_on() {
    let s = running(vec![
        task("T1", &[], TaskStatus::Done),
        task("T3", &["T1"], TaskStatus::Ready),
        task("T4", &["T3"], TaskStatus::Pending),
        task("T5", &[], TaskStatus::Ready),
    ]);
    assert_eq!(next_split_request_id(&s, "T3"), "R1-split-T3-1");
    let (s, _) = step(&s, &split_request(1, "T3", "R1-split-T3-1"));
    assert_eq!(
        s.run.status,
        RunStatus::Running,
        "not Decomposing: that is the planning phase"
    );
    assert_eq!(s.run.split_requests, 1);
    assert_eq!(s.run.plan_requests, 0);
    assert_eq!(s.tasks["T3"].status, TaskStatus::NeedsHuman);
    assert_eq!(
        s.tasks["T3"].split_request.as_deref(),
        Some("R1-split-T3-1")
    );
    assert_eq!(s.tasks["T4"].status, TaskStatus::Blocked, "dependents wait");
    assert_eq!(
        s.tasks["T5"].status,
        TaskStatus::Ready,
        "independent work is unaffected"
    );
    assert_eq!(next_split_request_id(&s, "T5"), "R1-split-T5-2");
}

#[test]
fn a_decompose_request_still_moves_the_run_to_decomposing() {
    let mut s = State::new(1);
    s.run.status = RunStatus::Provisioning;
    let e = ev(
        1,
        None,
        EventPayload::PlanRequested {
            request_id: "R1-decompose-1".into(),
            prompt_artifact: None,
            planner_kind: PlannerKind::Decompose,
            prompt_version: None,
        },
    );
    let (s, _) = step(&s, &e);
    assert_eq!(s.run.status, RunStatus::Decomposing);
    assert_eq!((s.run.plan_requests, s.run.split_requests), (1, 0));
}

fn created(seq: u64, c: TaskCard, parent: &str) -> Event {
    ev(
        seq,
        Some(&c.id.clone()),
        EventPayload::TaskCreated {
            card_artifact: None,
            parent: Some(parent.into()),
            card: Some(Box::new(c)),
            group_id: Some("G1".into()),
        },
    )
}

#[test]
fn task_split_swaps_the_parent_for_its_children_everywhere() {
    let mut t5 = task("T5", &[], TaskStatus::Ready);
    t5.conflicts_with = vec!["T3".into(), "T9".into()];
    let s = running(vec![
        task("T1", &[], TaskStatus::Done),
        task("T3", &["T1"], TaskStatus::Ready),
        task("T4", &["T3", "T1"], TaskStatus::Pending),
        t5,
    ]);
    let (s, _) = step(&s, &split_request(1, "T3", "R1-split-T3-1"));
    // the cards arrive completed: the first child starts where the parent would have
    let (s, _) = step(&s, &created(2, card("T3.1", &["T1"]), "T3"));
    let (s, _) = step(&s, &created(3, card("T3.2", &["T3.1"]), "T3"));
    let split = ev(
        4,
        Some("T3"),
        EventPayload::TaskSplit {
            children: vec!["T3.1".into(), "T3.2".into()],
            plan_patch_artifact: None,
        },
    );
    let (s, _) = step(&s, &split);
    let t3 = &s.tasks["T3"];
    assert_eq!(t3.status, TaskStatus::Superseded);
    assert!(t3.split_request.is_none());
    assert_eq!(s.tasks["T4"].depends_on, ["T3.1", "T3.2", "T1"]);
    assert_eq!(
        s.tasks["T4"].status,
        TaskStatus::Pending,
        "unblocked: its new dependencies are not done"
    );
    assert_eq!(s.tasks["T5"].conflicts_with, ["T3.1", "T3.2", "T9"]);
    assert_eq!(
        s.tasks["T3.1"].status,
        TaskStatus::Ready,
        "its dependency is done"
    );
    assert_eq!(s.tasks["T3.2"].status, TaskStatus::Pending);
    assert_eq!(s.counters.tasks_total, 6);
}

#[test]
fn retry_on_a_parked_task_drops_its_split_request() {
    let s = running(vec![task("T3", &[], TaskStatus::Ready)]);
    let (s, _) = step(&s, &split_request(1, "T3", "R1-split-T3-1"));
    assert!(s.tasks["T3"].split_request.is_some());
    let retry = ev(
        2,
        None,
        EventPayload::UserCommand {
            name: UserCommandName::Retry,
            args: json!({"task_id": "T3"}),
        },
    );
    let (s, _) = step(&s, &retry);
    assert!(s.tasks["T3"].split_request.is_none());
    assert_ne!(s.tasks["T3"].status, TaskStatus::NeedsHuman);
}

#[test]
fn the_ladder_asks_for_a_split_until_the_id_is_too_deep() {
    let cfg = CoreConfig::default(); // max_split_depth 2
    let mut t = TaskState::new("T7", TaskKind::Implement, "c", 2, vec![]);
    t.attempts_counted = 1;
    let (_, to, change) = for_task(&t, FailureClass::TaskTooLarge, "l", &cfg).unwrap();
    assert_eq!(to, 4);
    assert_eq!(change["split"], true);
    t.id = "T7.1".into();
    assert_eq!(
        for_task(&t, FailureClass::TaskTooLarge, "l", &cfg)
            .unwrap()
            .1,
        4
    );
    // T7.1.1 has been split twice already: nothing stronger and no replan, so a human
    t.id = "T7.1.1".into();
    assert_eq!(
        for_task(&t, FailureClass::TaskTooLarge, "l", &cfg)
            .unwrap()
            .1,
        7
    );
}

#[test]
fn three_identical_failures_go_to_a_split_when_nothing_is_stronger() {
    let cfg = CoreConfig::default();
    let mut t = TaskState::new("T7", TaskKind::Implement, "c", 2, vec![]);
    t.attempts_counted = 2;
    t.signature_history = vec!["x".into(), "x".into()];
    let (_, to, _) = for_task(&t, FailureClass::TestAssert, "x", &cfg).unwrap();
    assert_eq!(to, 4);
}
