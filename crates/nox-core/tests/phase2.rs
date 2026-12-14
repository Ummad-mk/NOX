//! Phase 2 tests: totality, determinism, no-dispatch-before-deps, ladder termination, normalization, D/P lint, replay.

use nox_core::classify::class_name;
use nox_core::normalize::*;
use nox_core::state::{State, TaskState};
use nox_core::*;
use nox_protocol::*;

fn ev(seq: u64, payload: EventPayload) -> Event {
    Event {
        seq,
        v: 1,
        run_id: 1,
        ts: "2026-12-03T00:00:00.000Z".into(),
        task_id: None,
        attempt: None,
        candidate: None,
        payload,
    }
}

// ---------------- totality + determinism ----------------

#[test]
fn step_total_and_deterministic_and_invariant_on_garbage() {
    let s = State::new(1);
    // feed arbitrary invalid events; never panic; identical output twice
    let payloads = vec![
        EventPayload::DesignApproved {
            design_version: 99,
            note: None,
        },
        EventPayload::MergeSucceeded {
            new_head: "x".into(),
            old_head: "y".into(),
        },
        EventPayload::PlanAccepted {
            plan_artifact: None,
            task_count: 3,
            group_count: 1,
        },
        EventPayload::AttemptFinished {
            status: AdapterRunStatus::Crashed,
            summary: None,
            output_artifact: None,
            tokens: None,
        },
        EventPayload::FailureClassified {
            class: FailureClass::Oom,
            signature: "z".into(),
            evidence_excerpt: "".into(),
        },
        EventPayload::Unknown,
    ];
    for (i, p) in payloads.into_iter().enumerate() {
        let mut e = ev(i as u64 + 1, p);
        e.task_id = Some("T999".into());
        let a = step(&s, &e);
        let b = step(&s, &e);
        assert_eq!(a, b, "deterministic");
    }
}

#[test]
fn invalid_transition_emits_invariant_and_pauses() {
    let mut s = State::new(1);
    s.run.status = RunStatus::Running; // DesignApproved while Running = invalid
    let (s2, cmds) = step(
        &s,
        &ev(
            1,
            EventPayload::DesignApproved {
                design_version: 1,
                note: None,
            },
        ),
    );
    assert!(s2.paused);
    assert_eq!(s2.run.status, RunStatus::Paused);
    assert!(cmds.iter().any(
        |c| matches!(c, Command::Notify { message, .. } if message.contains("InvariantViolation"))
    ));
}

// ---------------- no dispatch before deps done ----------------

#[test]
fn no_dispatch_before_deps_done() {
    let mut s = State::new(1);
    s.run.status = RunStatus::Running;
    s.resource_snapshot.free_ram_mb = 1_000_000;
    let mut a = TaskState::new("T1", TaskKind::Implement, "x", 1, vec![]);
    a.status = TaskStatus::Running;
    let mut b = TaskState::new("T2", TaskKind::Implement, "x", 1, vec!["T1".into()]);
    b.status = TaskStatus::Ready;
    s.tasks.insert("T1".into(), a);
    s.tasks.insert("T2".into(), b);
    s.router_decisions.insert("T2".into(), "m".into());
    // room for a second agent and a chosen model, so only the dependency can hold T2 back
    s.config.max_parallel_agents = 2;
    s.run.dynamic_cap = 2;
    s.tasks.get_mut("T2").unwrap().model_id = Some("m".into());
    let dispatches_t2 = |s: &State| {
        nox_core::schedule::tick(s, &"2026-12-03T00:00:00.000Z".into())
            .iter()
            .any(|c| matches!(c, Command::DispatchTask { task_id, .. } if task_id == "T2"))
    };
    // T2 ready but dep T1 not done -> schedule::tick must not dispatch T2
    assert!(!dispatches_t2(&s));
    // control: once T1 is done the same state does dispatch T2
    let mut done = s.clone();
    done.tasks.get_mut("T1").unwrap().status = TaskStatus::Done;
    assert!(dispatches_t2(&done));
    // explicit invalid TaskDispatched event also blocked
    let (s2, _c) = step(&s, &{
        let mut e = ev(
            1,
            EventPayload::TaskDispatched {
                executor_id: "e".into(),
                resources_granted: serde_json::json!({}),
                base_commit: "x".into(),
            },
        );
        e.task_id = Some("T2".into());
        e
    });
    assert!(s2.paused || s2.tasks["T2"].status != TaskStatus::Running);
}

// ---------------- ladder termination ----------------

#[test]
fn ladder_termination_property() {
    use nox_core::ladder::*;
    let task = dummy_task();
    for class in ALL_CLASSES.iter().copied().filter(|c| {
        !matches!(
            c,
            FailureClass::Env | FailureClass::Infra | FailureClass::Flaky
        )
    }) {
        let mut st = TaskLadderState::default();
        let cfg = LadderConfig {
            max_attempts_per_task: 6,
            max_split_depth: 2,
            max_replans_per_run: 2,
            has_stronger_model: false,
            max_model_rank: 1,
            current_model_rank: 1,
            ..Default::default()
        };
        let mut steps = 0;
        loop {
            let d = next(&st, class, "sig", &task, &cfg);
            steps += 1;
            st.attempts_counted += u32::from(d.counted);
            if d.counted {
                st.signature_history.push("sig".into());
            }
            st.rung = match d.rung {
                Rung::R0 => 0,
                Rung::R1 => 1,
                Rung::R2 => 2,
                Rung::R3 => 3,
                Rung::R4 => 4,
                Rung::R5 => 5,
                Rung::R6 => 6,
                Rung::R7 => 7,
            };
            if d.needs_human {
                break;
            }
            if steps > 1000 {
                panic!("ladder did not terminate for {class:?}");
            }
        }
        // I7: a task never gets more counted attempts than its budget
        assert!(
            st.attempts_counted <= cfg.max_attempts_per_task,
            "{class:?}: {} counted attempts",
            st.attempts_counted
        );
    }
}

const ALL_CLASSES: [FailureClass; 16] = [
    FailureClass::Syntax,
    FailureClass::Type,
    FailureClass::TestAssert,
    FailureClass::ImportMissing,
    FailureClass::EditApplyFailed,
    FailureClass::ContractMismatch,
    FailureClass::ContextMissing,
    FailureClass::TaskTooLarge,
    FailureClass::BoundaryViolation,
    FailureClass::IntegrationFailure,
    FailureClass::Env,
    FailureClass::Timeout,
    FailureClass::Oom,
    FailureClass::Infra,
    FailureClass::Flaky,
    FailureClass::Unknown,
];

fn dummy_task() -> TaskCard {
    TaskCard {
        id: "T1".into(),
        title: "t".into(),
        kind: TaskKind::Implement,
        component: "x".into(),
        goal: "g".into(),
        depends_on: vec![],
        conflicts_with: vec![],
        files_write: vec!["x".into()],
        files_read: vec![],
        contracts: vec![],
        locks: vec![],
        steps: vec![],
        boundaries: vec![],
        hints: vec![],
        examples: vec![],
        pitfalls: vec![],
        checks: vec![],
        difficulty: 1,
        est_context_tokens: 100,
        subagent: None,
        skills: vec![],
    }
}

// ---------------- normalization: >=20 pairs ----------------

#[test]
fn normalization_at_least_20_pairs() {
    // same error, different paths/line numbers/timestamps => same signature_strict
    let cases: Vec<(&str, &str, &str)> = vec![
        (
            "SyntaxError: invalid syntax\n  File \"/a/b/c.py\", line 1",
            "SyntaxError: invalid syntax\n  File \"C:\\x\\y\\c.py\", line 42",
            "SYNTAX",
        ),
        (
            "error[E0308]: mismatched types\n --> src/main.rs:1:5",
            "error[E0308]: mismatched types\n --> src/main.rs:99:3",
            "TYPE",
        ),
        (
            "ModuleNotFoundError: No module named 'foo'",
            "ModuleNotFoundError: No module named 'foo'",
            "IMPORT_MISSING",
        ),
        (
            "TypeError: x is not a function\n at /a/b.js:1:1",
            "TypeError: x is not a function\n at C:\\z\\b.js:9:9",
            "TYPE",
        ),
        (
            "AssertionError\n at line 5",
            "AssertionError\n at line 500",
            "TEST_ASSERT",
        ),
        (
            "panicked at 'assertion failed', src/lib.rs:1:5",
            "panicked at 'assertion failed', src/lib.rs:99:5",
            "TEST_ASSERT",
        ),
        (
            "error TS2322: Type 'string' is not assignable\nat a.ts:1",
            "error TS2322: Type 'string' is not assignable\nat a.ts:2",
            "TYPE",
        ),
        (
            "fatal error: foo.h: No such file",
            "fatal error: foo.h: No such file",
            "IMPORT_MISSING",
        ),
    ];
    // build 20+ pairs by varying paths/line numbers/timestamps on a base set
    let bases = vec![
        "SyntaxError: bad",
        "TypeError: bad",
        "AssertionError",
        "ModuleNotFoundError: No module named 'x'",
        "error: expected expression",
        "unresolved import `x`",
        "Cannot find module 'x'",
        "incompatible types",
        "panicked at",
        "test result: FAILED",
        "FAIL",
        "SyntaxError: Unexpected token",
        "E0432",
        "TS2307",
        "undefined reference",
        "error[E0425]",
        "static assertion failed",
        "Cannot find symbol",
        "no matching function",
        "out of memory",
        "Killed",
    ];
    let mut checked = 0;
    for b in &bases {
        let p1 = format!("{b}\n at /a/x.py:1:1 2026-12-03T00:00:00.000Z 0xdeadbeef");
        let p2 = format!("{b}\n at C:\\b\\x.py:99:99 2027-01-01T01:02:03.456Z 0x0000001");
        let s1 = excerpt(&p1, "").0;
        let s2 = excerpt(&p2, "").0;
        assert_eq!(s1, s2, "normalize stable: {b}");
        checked += 1;
    }
    for (a, b, _c) in &cases {
        assert_eq!(excerpt(a, "").0, excerpt(b, "").0);
        checked += 1;
    }
    assert!(checked >= 20, "checked {checked}");
    // different errors => different signatures
    assert_ne!(
        signature_strict("SYNTAX", &excerpt("SyntaxError: a", "SyntaxError").0),
        signature_strict("SYNTAX", &excerpt("SyntaxError: b", "SyntaxError").0)
    );
    let _ = class_name;
}

// ---------------- replay ----------------

#[test]
fn replay_identical_commands() {
    let scenario = vec![
        ev(
            1,
            EventPayload::RunCreated {
                goal: "g".into(),
                config_hash: "h".into(),
            },
        ),
        ev(
            2,
            EventPayload::DesignReceived {
                request_id: "r".into(),
                raw_artifact: None,
                parsed_artifact: None,
                lint_errors: vec![],
            },
        ),
        ev(
            3,
            EventPayload::StubsCommitted {
                commit: "c0".into(),
                files: vec![],
            },
        ),
        ev(
            4,
            EventPayload::PlanAccepted {
                plan_artifact: None,
                task_count: 1,
                group_count: 1,
            },
        ),
        {
            let mut e = ev(
                5,
                EventPayload::TaskCreated {
                    card_artifact: None,
                    parent: None,
                    card: None,
                    group_id: None,
                },
            );
            e.task_id = Some("T1".into());
            e
        },
        {
            let mut e = ev(6, EventPayload::TaskReady { reason: None });
            e.task_id = Some("T1".into());
            e
        },
    ];
    let run = |events: &[Event]| {
        let mut s = State::new(1);
        let mut log = Vec::new();
        for e in events {
            let (ns, c) = step(&s, e);
            s = ns;
            log.push(c);
        }
        log
    };
    assert_eq!(run(&scenario), run(&scenario), "replay identical");
}

// ---------------- user commands ----------------

fn user(seq: u64, name: UserCommandName, task: Option<&str>) -> Event {
    let args = match task {
        Some(t) => serde_json::json!({ "task_id": t }),
        None => serde_json::json!({}),
    };
    ev(seq, EventPayload::UserCommand { name, args })
}

#[test]
fn user_pause_leaves_a_finished_run_finished() {
    for done in [RunStatus::Finished, RunStatus::Failed, RunStatus::Aborted] {
        let mut s = State::new(1);
        s.run.status = done;
        let (s2, _) = step(&s, &user(1, UserCommandName::Pause, None));
        assert_eq!(s2.run.status, done);
        let (s3, _) = step(&s2, &user(2, UserCommandName::Resume, None));
        assert_eq!(s3.run.status, done, "resume revived a {done:?} run");
    }
}

#[test]
fn retry_gives_a_fresh_ladder_budget() {
    let mut s = State::new(1);
    s.run.status = RunStatus::Running;
    let mut t = TaskState::new("T1", TaskKind::Implement, "x", 1, vec![]);
    t.status = TaskStatus::NeedsHuman;
    t.class_counts.insert("TIMEOUT".into(), 1);
    t.conflict_requeues = 3;
    s.tasks.insert("T1".into(), t);
    let (s2, _) = step(&s, &user(1, UserCommandName::Retry, Some("T1")));
    let t = &s2.tasks["T1"];
    assert!(t.class_counts.is_empty());
    assert_eq!(t.conflict_requeues, 0);
    // a first TIMEOUT after the retry goes to R1, not straight to R7 (needs_human)
    let (_, rung, _) = nox_core::ladder::for_task(
        t,
        FailureClass::Timeout,
        "sig",
        &nox_core::state::CoreConfig::default(),
    )
    .expect("counted");
    assert_eq!(rung, 1);
}

#[test]
fn retry_during_final_acceptance_reopens_the_run() {
    let mut s = State::new(1);
    s.run.status = RunStatus::Finalizing;
    let mut done = TaskState::new("T1", TaskKind::Implement, "x", 1, vec![]);
    done.status = TaskStatus::Done;
    let mut gave_up = TaskState::new("T2", TaskKind::Implement, "x", 1, vec![]);
    gave_up.status = TaskStatus::Abandoned;
    s.tasks.insert("T1".into(), done);
    s.tasks.insert("T2".into(), gave_up);
    let (s2, _) = step(&s, &user(1, UserCommandName::Retry, Some("T2")));
    assert_eq!(s2.run.status, RunStatus::Running);
    assert!(!s2.tasks["T2"].status.is_terminal());
    // retrying a task that cannot be retried leaves final acceptance alone
    let (s3, _) = step(&s, &user(1, UserCommandName::Retry, Some("T1")));
    assert_eq!(s3.run.status, RunStatus::Finalizing);
}
