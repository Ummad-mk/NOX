//! Cloud capacity (spec 2.14 / 8.3 / 8.9, P11): token buckets, Retry-After, circuit breaker,
//! rerouting to another backend.

mod common;
use common::*;
use nox_protocol::*;
use nox_testkit::mock_adapter::max_concurrency;
use serde_json::json;
use std::time::{Duration, Instant};

fn two_backends(p: &Proj, parallel: &str) {
    let mock = env!("CARGO_BIN_EXE_mock-adapter");
    let a = p.dir.join("script-a.json");
    let b = p.dir.join("script-b.json");
    std::fs::write(
        p.dir.join("nox.toml"),
        format!(
            "[executor]\ndefault_timeout_s = 30\n\n[parallel]\nmax_parallel_agents = 4\n\
             max_parallel_checks = 4\nmin_free_ram_mb = 0\nbackoff_s = [0]\n{parallel}\n\n\
             [[agents.backends]]\nid = \"a\"\ncommand = [{mock:?}, \"--script\", {:?}]\nslots = 2\n\n\
             [[agents.backends]]\nid = \"b\"\ncommand = [{mock:?}, \"--script\", {:?}]\nslots = 2\n",
            a.display().to_string(),
            b.display().to_string(),
        ),
    )
    .unwrap();
}

fn write_scripts(p: &Proj, a: serde_json::Value, b: serde_json::Value) {
    let wrap =
        |tasks: serde_json::Value| json!({"log_file": p.log.display().to_string(), "tasks": tasks});
    std::fs::write(
        p.dir.join("script-a.json"),
        serde_json::to_vec_pretty(&wrap(a)).unwrap(),
    )
    .unwrap();
    std::fs::write(
        p.dir.join("script-b.json"),
        serde_json::to_vec_pretty(&wrap(b)).unwrap(),
    )
    .unwrap();
}

fn events(p: &Proj, run: i64) -> Vec<Event> {
    nox_runtime::Store::open_readonly(p.dir.join(".nox/nox.db"))
        .unwrap()
        .events_since(run, 0, None)
        .unwrap()
}

#[test]
fn p11_rate_limit_storm_opens_the_circuit_and_tasks_finish_on_the_other_backend() {
    let p = project("p11", &[]);
    // stay on `a` through failures (high reroute_after_ticks) until the circuit opens, then move
    two_backends(
        &p,
        "circuit_failures = 3\ncircuit_open_s = 600\nreroute_after_ticks = 1000\n",
    );
    let rate = json!([{
        "rpc_error": {
            "code": nox_protocol::rpc_error::RATE_LIMITED,
            "message": "rate limit"
        }
    }]);
    let ok = |f: &str| json!([writes(50, &[(f, "x")])]);
    write_scripts(
        &p,
        json!({"T1": rate, "T2": rate, "T3": rate, "T4": rate}),
        json!({
            "T1": ok("f1.txt"), "T2": ok("f2.txt"), "T3": ok("f3.txt"), "T4": ok("f4.txt")
        }),
    );
    let run = p.seed(vec![
        task("T1", &["f1.txt"], &[]),
        task("T2", &["f2.txt"], &[]),
        task("T3", &["f3.txt"], &[]),
        task("T4", &["f4.txt"], &[]),
    ]);
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    let ev = events(&p, run);
    assert!(
        ev.iter().any(|e| matches!(
            e.payload,
            EventPayload::ModelCircuitOpened { ref model_id } if model_id == "a"
        )),
        "expected circuit open on a; kinds: {:?}",
        ev.iter().map(|e| e.payload.kind_str()).collect::<Vec<_>>()
    );
    assert!(
        ev.iter().any(|e| matches!(
            e.payload,
            EventPayload::ModelSelected { ref model_id, .. } if model_id == "b"
        )),
        "expected a task on b"
    );
    for t in ["T1", "T2", "T3", "T4"] {
        assert_eq!(p.tasks()[t].0, "done", "{t} {:?}", p.tasks());
    }
}

#[test]
fn a_low_rpm_limit_allows_only_one_grant_per_minute() {
    let p = project("rpm", &[]);
    let mock = env!("CARGO_BIN_EXE_mock-adapter");
    // stall quickly once every ready task is waiting on the rpm bucket (the window is 60 s)
    std::fs::write(
        p.dir.join("nox.toml"),
        format!(
            "[executor]\ndefault_timeout_s = 30\n\n[limits]\nstall_timeout_s = 2\n\n             [parallel]\nmax_parallel_agents = 4\nmax_parallel_checks = 4\nmin_free_ram_mb = 0\n             backoff_s = [0]\n\n             [[agents.backends]]\nid = \"default\"\ncommand = [{mock:?}, \"--script\", {:?}]\n             slots = 4\nrpm_limit = 1\n",
            p.script.display().to_string(),
        ),
    )
    .unwrap();
    let mut script = serde_json::Map::new();
    let mut tasks = vec![];
    for i in 1..=3 {
        let id = format!("T{i}");
        let f = format!("f{i}.txt");
        script.insert(id.clone(), json!([writes(50, &[(&f, "x")])]));
        tasks.push(task(&id, &[&f], &[]));
    }
    p.script(script.into());
    let run = p.seed(tasks);
    let (code, lines) = p.run(None);
    assert_eq!(
        code, 5,
        "expected pause while the rpm window blocks the rest: {lines:#?}"
    );
    assert_eq!(max_concurrency(&p.calls()), 1, "{:#?}", p.calls());
    let grants = events(&p, run)
        .iter()
        .filter(|e| matches!(e.payload, EventPayload::GrantIssued { .. }))
        .count();
    assert_eq!(grants, 1, "only one grant fits in the rpm bucket");
}

#[test]
fn retry_after_from_the_adapter_schedules_the_backoff() {
    let p = project("retryafter", &[]);
    p.config_with(1, "circuit_failures = 0\n", "");
    p.script(json!({
        "T1": [
            {
                "rpc_error": {
                    "code": nox_protocol::rpc_error::RATE_LIMITED,
                    "message": "Retry-After: 1",
                    "data": {"retry_after_s": 1}
                }
            },
            writes(10, &[("a.txt", "a")])
        ]
    }));
    let run = p.seed(vec![task("T1", &["a.txt"], &[])]);
    let started = Instant::now();
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    assert!(started.elapsed() >= Duration::from_millis(900));
    let delay = events(&p, run).iter().find_map(|e| match &e.payload {
        EventPayload::BackoffScheduled {
            target,
            delay_ms,
            reason,
        } if target == "default" && reason == "retry_after" => Some(*delay_ms),
        _ => None,
    });
    assert_eq!(delay, Some(1000));
}
