//! Ladder R6 in the reducer and the ladder: a replan request parks its task and stops dispatch,
//! `ReplanApplied` swaps everything unfinished for the new tasks, and the ladder asks for one
//! replan at a time, within the budget.

use nox_core::ladder::for_task;
use nox_core::schedule;
use nox_core::state::{State, TaskState};
use nox_core::step::{next_replan_request_id, step};
use nox_protocol::*;
use serde_json::json;

fn ev(seq: u64, task: Option<&str>, payload: EventPayload) -> Event {
    Event {
        seq,
        v: 1,
        run_id: 1,
        ts: "2026-12-17T00:00:00.000Z".into(),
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

fn replan_request(seq: u64, task: &str) -> Event {
    ev(
        seq,
        Some(task),
        EventPayload::PlanRequested {
            request_id: format!("R1-replan-{seq}"),
            prompt_artifact: None,
            planner_kind: PlannerKind::Replan,
            prompt_version: None,
        },
    )
}

#[test]
fn a_replan_request_parks_its_task_and_stops_new_dispatch() {
    let s = running(vec![
        task("T1", &[], TaskStatus::Done),
        task("T2", &["T1"], TaskStatus::Ready),
        task("T3", &["T2"], TaskStatus::Pending),
        task("T4", &["T1"], TaskStatus::Ready),
    ]);
    assert_eq!(next_replan_request_id(&s), "R1-replan-1");
    let (s, _) = step(&s, &replan_request(1, "T2"));
    assert_eq!(s.run.status, RunStatus::Decomposing);
    assert_eq!(s.run.replan_open.as_deref(), Some("R1-replan-1"));
    assert_eq!((s.run.replan_requests, s.run.plan_requests), (1, 0));
    assert_eq!(s.tasks["T2"].status, TaskStatus::NeedsHuman);
    assert_eq!(s.tasks["T2"].replan_request.as_deref(), Some("R1-replan-1"));
    assert_eq!(s.tasks["T3"].status, TaskStatus::Blocked);
    let cmds = schedule::tick(&s, &"2026-12-17T00:00:01.000Z".to_string());
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, Command::DispatchTask { .. })),
        "T4 is ready but nothing is dispatched while the replan is open: {cmds:?}"
    );
}

fn created(seq: u64, c: TaskCard) -> Event {
    ev(
        seq,
        Some(&c.id.clone()),
        EventPayload::TaskCreated {
            card_artifact: None,
            parent: None,
            card: Some(Box::new(c)),
            group_id: Some("G1".into()),
        },
    )
}

fn applied(seq: u64, frozen: &[&str], new: &[&str]) -> Event {
    ev(
        seq,
        None,
        EventPayload::ReplanApplied {
            failure_report_artifact: None,
            frozen_task_ids: frozen.iter().map(|s| s.to_string()).collect(),
            new_task_ids: new.iter().map(|s| s.to_string()).collect(),
        },
    )
}

#[test]
fn replan_applied_swaps_everything_unfinished_for_the_new_tasks() {
    let s = running(vec![
        task("T1", &[], TaskStatus::Done),
        task("T2", &["T1"], TaskStatus::Ready),
        task("T3", &["T2"], TaskStatus::Pending),
        task("T4", &["T1"], TaskStatus::Ready),
        task("T5", &[], TaskStatus::Abandoned),
    ]);
    let (s, _) = step(&s, &replan_request(1, "T2"));
    let (s, _) = step(&s, &created(2, card("T10", &["T1"])));
    let (s, _) = step(&s, &created(3, card("T11", &["T10"])));
    let (s, _) = step(&s, &applied(4, &["T1"], &["T10", "T11"]));
    for gone in ["T2", "T3", "T4"] {
        assert_eq!(s.tasks[gone].status, TaskStatus::Superseded, "{gone}");
    }
    assert!(s.tasks["T2"].replan_request.is_none());
    assert_eq!(s.tasks["T1"].status, TaskStatus::Done, "frozen");
    assert_eq!(
        s.tasks["T5"].status,
        TaskStatus::Abandoned,
        "finished tasks stay as they are"
    );
    assert_eq!(
        s.tasks["T10"].status,
        TaskStatus::Ready,
        "its only dependency is done"
    );
    assert_eq!(s.tasks["T11"].status, TaskStatus::Pending);
    assert_eq!(s.run.status, RunStatus::Running);
    assert_eq!((s.run.replans_used, s.run.replan_open.clone()), (1, None));
    assert_eq!(s.counters.tasks_total, 7);
}

#[test]
fn a_task_with_work_in_flight_is_never_superseded() {
    let s = running(vec![
        task("T1", &[], TaskStatus::Done),
        task("T2", &["T1"], TaskStatus::Ready),
        task("T4", &["T1"], TaskStatus::Running),
    ]);
    let (s, _) = step(&s, &replan_request(1, "T2"));
    let (s, _) = step(&s, &applied(2, &["T1"], &[]));
    assert_eq!(s.tasks["T4"].status, TaskStatus::Running);
    assert_eq!(s.tasks["T2"].status, TaskStatus::Superseded);
}

fn user(seq: u64, name: UserCommandName, task: &str) -> Event {
    ev(
        seq,
        None,
        EventPayload::UserCommand {
            name,
            args: json!({ "task_id": task }),
        },
    )
}

#[test]
fn retry_or_abandon_on_the_task_that_asked_cancels_the_replan() {
    for name in [UserCommandName::Retry, UserCommandName::Abandon] {
        let s = running(vec![
            task("T1", &[], TaskStatus::Done),
            task("T2", &["T1"], TaskStatus::Ready),
            task("T4", &["T1"], TaskStatus::Ready),
        ]);
        let (s, _) = step(&s, &replan_request(1, "T2"));
        assert_eq!(s.run.status, RunStatus::Decomposing);
        // another task's retry does not touch the open replan
        let (still, _) = step(&s, &user(2, UserCommandName::Retry, "T4"));
        assert_eq!(still.run.replan_open.as_deref(), Some("R1-replan-1"));
        let (s, _) = step(&s, &user(2, name, "T2"));
        assert!(s.run.replan_open.is_none(), "{name:?}");
        assert_eq!(s.run.status, RunStatus::Running, "{name:?}");
        assert!(s.tasks["T2"].replan_request.is_none());
    }
}

#[test]
fn the_ladder_replans_once_at_a_time_and_within_its_budget() {
    let mut s = State::new(1);
    s.config.max_split_depth = 0; // no R4; nothing is stronger, so no R5 either
    s.config.max_replans_per_run = 2;
    let mut t = TaskState::new("T7", TaskKind::Implement, "c", 2, vec![]);
    t.attempts_counted = 2;
    t.signature_history = vec!["x".into(), "x".into()];
    // three identical failures: R4 and R5 are out, so R6
    let (_, to, change) = for_task(&t, FailureClass::TestAssert, "x", &s).unwrap();
    assert_eq!(to, 6);
    assert_eq!(change["replan"], true);
    // a replan is already open: this one waits for a human
    s.run.replan_open = Some("R1-replan-1".into());
    assert_eq!(
        for_task(&t, FailureClass::TestAssert, "x", &s).unwrap().1,
        7
    );
    // the budget is spent
    s.run.replan_open = None;
    s.run.replans_used = 2;
    assert_eq!(
        for_task(&t, FailureClass::TestAssert, "x", &s).unwrap().1,
        7
    );
    // a second integration failure asks for a replan too
    s.run.replans_used = 0;
    let mut u = TaskState::new("T8", TaskKind::Implement, "c", 2, vec![]);
    u.class_counts.insert("INTEGRATION_FAILURE".into(), 1);
    assert_eq!(
        for_task(&u, FailureClass::IntegrationFailure, "i", &s)
            .unwrap()
            .1,
        6
    );
}
