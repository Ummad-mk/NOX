//! Phase 5a.10: cross-agent consistency (spec 8.10). O3 `signature` checks before the merge and
//! again after the rebase, `read_write_overlap = "allow_frozen"` for stubs, and the in-flight
//! rule: a reader of a file another task is rewriting gets the contract signatures, not the body.

mod common;
use common::*;
use nox_protocol::*;
use serde_json::{json, Value};

const STUB: &str = "def hash_password(pw: str) -> str:\n    raise NotImplementedError\n";
const GOOD: &str = "def hash_password(pw: str) -> str:\n    return 'h' + pw\n";
const DRIFTED: &str = "def hash_password(password: str) -> str:\n    return 'h' + password\n";

fn hash_contract() -> Contract {
    Contract {
        id: "C1".into(),
        kind: ContractKind::Function,
        owner: "auth".into(),
        name: "hash_password".into(),
        file: "auth/hash.py".into(),
        signature: "hash_password(pw: str) -> str".into(),
        behavior: "returns a salted hash".into(),
        errors: vec![],
        request: None,
        response: None,
    }
}

fn sig_check(task: &str) -> Check {
    Check::Signature {
        id: format!("{task}-sig"),
        tier: OracleTier::O3,
        contract: "C1".into(),
    }
}

fn prompt(p: &Proj, run: i64, task: &str, attempt: u32) -> String {
    std::fs::read_to_string(
        p.dir
            .join(".nox/prompts")
            .join(format!("R{run}-{task}-a{attempt}.md")),
    )
    .unwrap_or_default()
}

fn events(p: &Proj, run: i64) -> Vec<EventPayload> {
    let store = nox_runtime::Store::open_readonly(p.dir.join(".nox/nox.db")).unwrap();
    store
        .events_since(run, 0, None)
        .unwrap()
        .into_iter()
        .map(|e| e.payload)
        .collect()
}

fn overlap(p: &Proj, a: &str, b: &str) -> bool {
    let calls = p.calls();
    let (x, y) = (&calls_of(&calls, a)[0], &calls_of(&calls, b)[0]);
    x.start_ms < y.end_ms && y.start_ms < x.end_ms
}

#[test]
fn a_drifted_signature_fails_before_the_merge_and_the_retry_sees_expected_and_actual() {
    let p = project("sig-pre", &[("auth/hash.py", STUB)]);
    p.config(1, "");
    p.script(json!({"T1": [writes(50, &[("auth/hash.py", DRIFTED)]), writes(50, &[("auth/hash.py", GOOD)])]}));
    let mut t1 = task("T1", &["auth/hash.py"], &[]);
    t1.contracts = vec!["C1".into()];
    t1.checks.push(sig_check("T1"));
    let run = p.seed_designed(vec![t1], &[hash_contract()], &[]);
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    let failed: Vec<&Value> = lines
        .iter()
        .filter(|l| l["type"] == "attempt_failed" && l["task_id"] == "T1")
        .collect();
    assert_eq!(failed.len(), 1, "{lines:#?}");
    assert_eq!(failed[0]["class"], "CONTRACT_MISMATCH");
    assert_eq!(p.show(run, "auth/hash.py").as_deref(), Some(GOOD));
    let retry = prompt(&p, run, "T1", 2);
    assert!(
        retry.contains("expected: hash_password(pw: str) -> str")
            && retry.contains("actual: hash_password(password: str) -> str"),
        "the second attempt is told what differs:\n{retry}"
    );
    let ev = events(&p, run);
    assert!(
        ev.iter().any(|e| matches!(e, EventPayload::CheckFinished {
            check_id, phase: CheckPhase::PreMerge, status: CheckStatus::Fail, ..
        } if check_id == "T1-sig")),
        "the O3 failure is a pre_merge check result"
    );
}

#[test]
fn drift_merged_by_another_task_fails_the_signature_again_after_the_rebase() {
    // T1 breaks hash_password's signature but has no signature check of its own; T2 does. T2 passed
    // against the stub it started from, and only the rebase onto T1's merge shows the drift.
    let p = project("sig-post", &[("auth/hash.py", STUB)]);
    p.config(2, "[limits]\nmax_attempts_per_task = 1\n");
    p.script(json!({
        "T1": [writes(50, &[("auth/hash.py", DRIFTED)])],
        "T2": [writes(700, &[("api/login.py", "x = 1\n")])],
    }));
    let t1 = task("T1", &["auth/hash.py"], &[]);
    let mut t2 = task("T2", &["api/login.py"], &[]);
    t2.checks.push(sig_check("T2"));
    let run = p.seed_designed(vec![t1, t2], &[hash_contract()], &[]);
    let (code, lines) = p.run(None);
    assert_eq!(code, 4, "{lines:#?}");
    let ev = events(&p, run);
    let sig_results: Vec<(CheckPhase, CheckStatus)> = ev
        .iter()
        .filter_map(|e| match e {
            EventPayload::CheckFinished {
                check_id,
                phase,
                status,
                ..
            } if check_id == "T2-sig" => Some((*phase, *status)),
            _ => None,
        })
        .collect();
    assert_eq!(
        sig_results,
        [
            (CheckPhase::PreMerge, CheckStatus::Pass),
            (CheckPhase::PostRebase, CheckStatus::Fail)
        ]
    );
    assert_eq!(p.tasks()["T2"].0, "needs_human");
    assert_eq!(p.show(run, "api/login.py"), None, "never merged");
}

/// R reads `reads`; W rewrites it. W is harder, so it is dispatched first.
fn reader_and_writer(name: &str, overlap_mode: &str, reads: &str, stubs: &[&str]) -> (Proj, i64) {
    let p = project(name, &[("auth/hash.py", STUB), ("lib/util.py", "x = 1\n")]);
    p.config_with(2, &format!("read_write_overlap = \"{overlap_mode}\""), "");
    p.script(json!({
        "W": [writes(2000, &[(reads, GOOD)])],
        "R": [writes(600, &[("api/r.py", "r = 1\n")])],
    }));
    let mut w = task("W", &[reads], &[]);
    w.difficulty = 4;
    w.contracts = vec!["C1".into()];
    w.checks.push(sig_check("W"));
    let mut r = task("R", &["api/r.py"], &[]);
    r.difficulty = 1;
    r.files_read = vec![reads.into()];
    let run = p.seed_designed(vec![w, r], &[hash_contract()], stubs);
    (p, run)
}

#[test]
fn a_reader_of_a_frozen_stub_runs_beside_its_writer_and_gets_only_the_signature() {
    let (p, run) = reader_and_writer("frozen", "allow_frozen", "auth/hash.py", &["auth/hash.py"]);
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    assert!(
        overlap(&p, "W", "R"),
        "the stub is frozen: both run at once"
    );
    let r = prompt(&p, run, "R", 1);
    assert!(
        r.contains("Being rewritten by other tasks")
            && r.contains("`auth/hash.py`")
            && r.contains("`hash_password(pw: str) -> str`"),
        "{r}"
    );
    assert!(
        !prompt(&p, run, "W", 1).contains("Being rewritten"),
        "the writer reads nothing in flight"
    );
    assert_eq!(p.show(run, "auth/hash.py").as_deref(), Some(GOOD));
}

#[test]
fn a_reader_of_a_file_that_is_no_stub_still_waits_for_its_writer() {
    // `auth/hash.py` is not in the design's stubs here, so allow_frozen exempts nothing
    let (p, run) = reader_and_writer("not-a-stub", "allow_frozen", "auth/hash.py", &[]);
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    assert!(!overlap(&p, "W", "R"), "{:#?}", p.calls());
    assert!(!prompt(&p, run, "R", 1).contains("Being rewritten"));
}

#[test]
fn serialize_keeps_reader_and_writer_apart_even_for_a_stub() {
    let (p, run) = reader_and_writer("serialize", "serialize", "auth/hash.py", &["auth/hash.py"]);
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    assert!(!overlap(&p, "W", "R"), "{:#?}", p.calls());
    assert!(!prompt(&p, run, "R", 1).contains("Being rewritten"));
}
