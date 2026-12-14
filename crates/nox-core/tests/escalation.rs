//! Ladder R5 in the reducer: `LadderAdvanced{model, min_rank, set_level}` moves the task to the
//! stronger endpoint, resets its level and keeps it from falling back.

use nox_core::state::{State, TaskState};
use nox_core::step::step;
use nox_protocol::*;
use serde_json::json;

fn event(seq: u64, task: &str, payload: EventPayload) -> Event {
    Event {
        seq,
        v: 1,
        run_id: 1,
        ts: "2026-12-14T00:00:00.000Z".into(),
        task_id: Some(task.into()),
        attempt: Some(1),
        candidate: Some(1),
        payload,
    }
}

fn state_with(task: TaskState) -> State {
    let mut s = State::new(1);
    s.tasks.insert(task.id.clone(), task);
    s
}

#[test]
fn r5_sets_the_endpoint_the_level_and_the_floor_for_the_next_routing() {
    let mut t = TaskState::new("T1", TaskKind::Implement, "c", 2, vec![]);
    t.status = TaskStatus::Ready;
    t.model_id = Some("weak".into());
    t.level = 3;
    let mut s = state_with(t);
    s.router_decisions.insert("T1".into(), "weak".into());
    let ev = event(
        1,
        "T1",
        EventPayload::LadderAdvanced {
            from_rung: 1,
            to_rung: 5,
            change: json!({"rung": "R5", "model": "strong", "min_rank": 4, "set_level": 5}),
        },
    );
    let (s, _) = step(&s, &ev);
    let t = &s.tasks["T1"];
    assert_eq!(t.model_id.as_deref(), Some("strong"));
    assert_eq!(
        s.router_decisions["T1"], "strong",
        "no new SelectModel round"
    );
    assert_eq!(t.min_rank, 4);
    assert_eq!(t.level, 5);
    assert_eq!(t.rung, 5);
    assert_ne!(t.status, TaskStatus::NeedsHuman);
}

#[test]
fn a_ladder_step_without_a_model_leaves_the_routing_alone() {
    let mut t = TaskState::new("T1", TaskKind::Implement, "c", 2, vec![]);
    t.status = TaskStatus::Ready;
    t.model_id = Some("weak".into());
    t.min_rank = 2;
    let mut s = state_with(t);
    s.router_decisions.insert("T1".into(), "weak".into());
    let ev = event(
        1,
        "T1",
        EventPayload::LadderAdvanced {
            from_rung: 1,
            to_rung: 2,
            change: json!({"rung": "R2", "set_level": 5}),
        },
    );
    let (s, _) = step(&s, &ev);
    let t = &s.tasks["T1"];
    assert_eq!(t.model_id.as_deref(), Some("weak"));
    assert_eq!(t.min_rank, 2);
    assert_eq!(s.router_decisions["T1"], "weak");
}

#[test]
fn r3_turns_the_wide_context_on_for_good() {
    let mut t = TaskState::new("T1", TaskKind::Implement, "c", 2, vec![]);
    t.status = TaskStatus::Ready;
    let s = state_with(t);
    let ladder = |seq, to_rung, change| {
        event(
            seq,
            "T1",
            EventPayload::LadderAdvanced {
                from_rung: 0,
                to_rung,
                change,
            },
        )
    };
    let (s, _) = step(&s, &ladder(1, 3, json!({"rung": "R3", "context": "wide"})));
    assert!(s.tasks["T1"].wide_context);
    let (s, _) = step(&s, &ladder(2, 1, json!({"rung": "R1"})));
    assert!(s.tasks["T1"].wide_context, "R1 on the new context keeps it");
}
