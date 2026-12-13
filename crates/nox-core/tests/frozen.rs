//! `read_write_overlap = "allow_frozen"` (spec 8.2 rule 5) and the in-flight rule (spec 8.4 step 4).

use nox_core::inflight::{interfaces, Interface};
use nox_core::schedule::conflicts;
use nox_core::state::{CoreConfig, State, TaskState};
use nox_protocol::*;

fn card(id: &str, reads: &[&str], writes: &[&str]) -> TaskCard {
    TaskCard {
        id: id.into(),
        title: id.into(),
        kind: TaskKind::Implement,
        component: "c".into(),
        goal: "g".into(),
        depends_on: vec![],
        conflicts_with: vec![],
        files_write: writes.iter().map(|s| s.to_string()).collect(),
        files_read: reads.iter().map(|s| s.to_string()).collect(),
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

fn task(id: &str, reads: &[&str], writes: &[&str]) -> TaskState {
    TaskState::from_card(&card(id, reads, writes), "G1", 1)
}

fn cfg(serialize: bool, frozen: &[&str]) -> CoreConfig {
    CoreConfig {
        read_write_overlap_serialize: serialize,
        read_write_overlap_allow_frozen: !serialize,
        frozen: frozen.iter().map(|s| s.to_string()).collect(),
        ..CoreConfig::default()
    }
}

#[test]
fn serialize_blocks_every_read_write_overlap() {
    let reader = task("R", &["auth/hash.py"], &["api/r.py"]);
    let writer = task("W", &[], &["auth/hash.py"]);
    assert!(conflicts(&reader, &writer, &cfg(true, &["auth/hash.py"])));
}

#[test]
fn allow_frozen_lets_a_reader_overlap_a_stub_only() {
    let reader = task("R", &["auth/hash.py", "auth/util.py"], &["api/r.py"]);
    let on_stub = task("W1", &[], &["auth/hash.py"]);
    let on_other = task("W2", &[], &["auth/util.py"]);
    let c = cfg(false, &["auth/hash.py"]);
    assert!(!conflicts(&reader, &on_stub, &c), "a frozen stub is exempt");
    assert!(
        conflicts(&reader, &on_other, &c),
        "a file that is no stub still serializes"
    );
    assert!(
        conflicts(&reader, &on_stub, &cfg(false, &[])),
        "no stubs, nothing is exempt"
    );
}

#[test]
fn allow_frozen_exempts_only_overlaps_that_are_certainly_one_stub() {
    let c = cfg(false, &["auth/hash.py"]);
    // the writer's literal path is the only file the two patterns can share
    let glob_reader = task("R", &["auth/*.py"], &["api/r.py"]);
    assert!(!conflicts(
        &glob_reader,
        &task("W", &[], &["auth/hash.py"]),
        &c
    ));
    // both are wildcards: they may share a file that is no stub
    assert!(conflicts(&glob_reader, &task("W", &[], &["auth/**"]), &c));
    // the same holds the other way round
    let stub_reader = task("R", &["auth/hash.py"], &["api/r.py"]);
    assert!(!conflicts(&stub_reader, &task("W", &[], &["auth/**"]), &c));
}

#[test]
fn allow_frozen_does_not_touch_write_write_conflicts() {
    let a = task("A", &[], &["auth/hash.py"]);
    let b = task("B", &[], &["auth/hash.py"]);
    assert!(conflicts(&a, &b, &cfg(false, &["auth/hash.py"])));
}

fn contract(id: &str, file: &str, signature: &str) -> Contract {
    Contract {
        id: id.into(),
        kind: ContractKind::Function,
        owner: "c".into(),
        name: id.into(),
        file: file.into(),
        signature: signature.into(),
        behavior: String::new(),
        errors: vec![],
        request: None,
        response: None,
    }
}

fn state(tasks: Vec<(TaskState, TaskStatus)>) -> State {
    let mut s = State::new(1);
    for (mut t, status) in tasks {
        t.status = status;
        s.tasks.insert(t.id.clone(), t);
    }
    s
}

#[test]
fn a_reader_gets_signatures_of_files_an_active_task_writes() {
    let contracts = vec![
        contract("C1", "auth/hash.py", "hash_password(pw: str) -> str"),
        contract("C2", "auth/hash.py", "verify(pw: str, h: str) -> bool"),
        contract("C3", "auth/other.py", "other() -> None"),
    ];
    let s = state(vec![
        (
            task("R", &["auth/*.py", "notes.md"], &["api/r.py"]),
            TaskStatus::Running,
        ),
        (task("W", &[], &["auth/hash.py"]), TaskStatus::Running),
    ]);
    assert_eq!(
        interfaces(&s, "R", &contracts),
        vec![Interface {
            file: "auth/hash.py".into(),
            signatures: vec![
                "hash_password(pw: str) -> str".into(),
                "verify(pw: str, h: str) -> bool".into()
            ],
        }],
        "C3's file is read but nobody writes it; notes.md is nobody's"
    );
}

#[test]
fn a_plain_read_path_is_listed_even_without_a_contract() {
    let s = state(vec![
        (
            task("R", &["lib/util.py"], &["api/r.py"]),
            TaskStatus::Running,
        ),
        (task("W", &[], &["lib/**"]), TaskStatus::Verifying),
    ]);
    assert_eq!(
        interfaces(&s, "R", &[]),
        vec![Interface {
            file: "lib/util.py".into(),
            signatures: vec![]
        }]
    );
}

#[test]
fn only_active_tasks_count_and_never_the_reader_itself() {
    let contracts = vec![contract(
        "C1",
        "auth/hash.py",
        "hash_password(pw: str) -> str",
    )];
    for status in [
        TaskStatus::Pending,
        TaskStatus::Ready,
        TaskStatus::Done,
        TaskStatus::NeedsHuman,
    ] {
        let s = state(vec![
            (
                task("R", &["auth/hash.py"], &["api/r.py"]),
                TaskStatus::Running,
            ),
            (task("W", &[], &["auth/hash.py"]), status),
        ]);
        assert!(interfaces(&s, "R", &contracts).is_empty(), "{status:?}");
    }
    // a task that reads and writes the same file is not "another task"
    let s = state(vec![(
        task("R", &["auth/hash.py"], &["auth/hash.py"]),
        TaskStatus::Running,
    )]);
    assert!(interfaces(&s, "R", &contracts).is_empty());
}
