//! Resource ledger end to end (spec 8.3, P6): endpoint slots, RAM per grant for local endpoints,
//! dispatch waiting for RAM and resuming. Free RAM comes from `NOX_FAKE_FREE_RAM_FILE`; this binary
//! owns that variable.

mod common;
use common::*;
use nox_protocol::*;
use nox_testkit::mock_adapter::max_concurrency;
use serde_json::json;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn fake_ram(p: &Proj, mb: u64) -> PathBuf {
    let f = p.dir.join(".nox/fake-free-ram");
    std::fs::write(&f, mb.to_string()).unwrap();
    std::env::set_var("NOX_FAKE_FREE_RAM_FILE", &f);
    f
}

fn toml(p: &Proj, max_parallel: u32, min_free: u64, backend: &str) {
    std::fs::write(
        p.dir.join("nox.toml"),
        format!(
            "[executor]\ndefault_timeout_s = 30\n\n[parallel]\nmax_parallel_agents = {max_parallel}\n\
             max_parallel_checks = 4\nmin_free_ram_mb = {min_free}\n\n\
             [[agents.backends]]\nid = \"m\"\ncommand = [{:?}, \"--script\", {:?}]\n{backend}\n",
            env!("CARGO_BIN_EXE_mock-adapter"),
            p.script.display().to_string(),
        ),
    )
    .unwrap();
}

fn independent(p: &Proj, n: usize, delay_ms: u64) -> i64 {
    let mut script = serde_json::Map::new();
    let mut tasks = vec![];
    for i in 1..=n {
        let id = format!("T{i}");
        let f = format!("f{i}.txt");
        script.insert(id.clone(), json!([writes(delay_ms, &[(&f, "x")])]));
        tasks.push(task(&id, &[&f], &[]));
    }
    p.script(script.into());
    p.seed(tasks)
}

fn events(p: &Proj, run: i64) -> Vec<Event> {
    nox_runtime::Store::open_readonly(p.dir.join(".nox/nox.db"))
        .unwrap()
        .events_since(run, 0, None)
        .unwrap()
}

#[test]
fn p06_one_slot_endpoint_runs_one_task_at_a_time_under_cap_four() {
    let p = project("p06slots", &[]);
    fake_ram(&p, 64_000);
    toml(&p, 4, 0, "slots = 1");
    independent(&p, 4, 300);
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    assert_eq!(max_concurrency(&p.calls()), 1);
}

#[test]
fn p06_low_ram_holds_dispatch_until_a_sample_recovers() {
    let p = project("p06ram", &[]);
    let f = fake_ram(&p, 500);
    toml(&p, 2, 1000, "slots = 2");
    let run = independent(&p, 2, 50);
    let writer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(1500));
        std::fs::write(f, "20000").unwrap();
    });
    let started = Instant::now();
    let (code, lines) = p.run(None);
    writer.join().unwrap();
    assert_eq!(code, 0, "{lines:#?}");
    assert!(started.elapsed() >= Duration::from_millis(1400));
    let ev = events(&p, run);
    let recovered = ev
        .iter()
        .find(|e| {
            matches!(
                e.payload,
                EventPayload::ResourceSample {
                    free_ram_mb: 20000,
                    ..
                }
            )
        })
        .map(|e| e.seq)
        .expect("recovery sample");
    // the 1.5 s wait logs the low value once, not on every 200 ms tick
    let low_samples = ev
        .iter()
        .filter(|e| {
            matches!(
                e.payload,
                EventPayload::ResourceSample {
                    free_ram_mb: 500,
                    ..
                }
            )
        })
        .count();
    assert!(
        (1..=2).contains(&low_samples),
        "{low_samples} samples of 500 MB"
    );
    let first_grant = ev
        .iter()
        .find(|e| matches!(e.payload, EventPayload::GrantIssued { .. }))
        .map(|e| e.seq)
        .unwrap();
    assert!(
        first_grant > recovered,
        "granted at #{first_grant} before RAM recovered at #{recovered}"
    );
}

#[test]
fn local_endpoint_ram_limits_concurrency_below_its_slots() {
    let p = project("p06local", &[]);
    fake_ram(&p, 10_000);
    // 16k context over 2 slots → 8k per slot × 100 MB/1k = 800 MB KV; the first grant also loads
    // the 8000 MB weights: 10000 − 8800 = 1200 ≥ 1000, but a second 800 MB grant would leave 400
    toml(
        &p,
        2,
        1000,
        "slots = 2\nkind = \"local\"\ncontext_window_tokens = 16000\nram_per_1k_ctx_mb = 100\nram_base_mb = 8000",
    );
    let run = independent(&p, 2, 300);
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    assert_eq!(max_concurrency(&p.calls()), 1);
    let rams: Vec<u64> = events(&p, run)
        .iter()
        .filter_map(|e| match &e.payload {
            EventPayload::GrantIssued { resources, .. } => resources["ram_mb"].as_u64(),
            _ => None,
        })
        .collect();
    assert_eq!(rams, [8800, 8800]);
}

#[test]
fn local_grant_cost_comes_from_the_backend_config() {
    let p = project("p06cost", &[]);
    toml(
        &p,
        1,
        1000,
        "kind = \"local\"\ncontext_window_tokens = 8000\nram_per_1k_ctx_mb = 100\nram_base_mb = 9000",
    );
    let mut s = nox_runtime::exec::initial_state(&p.dir, 1);
    s.resource_snapshot.free_ram_mb = 4_000;
    assert_eq!(nox_core::ledger::grant_ram(&s, "m", 0), 9800);
    assert!(!nox_core::ledger::ram_fits(&s, 0, 9800));
    s.resource_snapshot.free_ram_mb = 11_000;
    assert!(nox_core::ledger::ram_fits(&s, 0, 9800));
}

#[test]
fn check_sets_wait_for_ram() {
    let p = project("p06checks", &[]);
    let f = fake_ram(&p, 100);
    let writer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(1200));
        std::fs::write(f, "5000").unwrap();
    });
    let t = Instant::now();
    nox_runtime::worker::wait_for_ram(1000, Duration::from_secs(10));
    writer.join().unwrap();
    assert!(t.elapsed() >= Duration::from_millis(1100) && t.elapsed() < Duration::from_secs(5));
    // never enough: gives up after the maximum
    fake_ram(&p, 100);
    let t = Instant::now();
    nox_runtime::worker::wait_for_ram(1000, Duration::from_secs(1));
    assert!(t.elapsed() >= Duration::from_secs(1) && t.elapsed() < Duration::from_secs(3));
    // no floor: no wait
    let t = Instant::now();
    nox_runtime::worker::wait_for_ram(0, Duration::from_secs(10));
    assert!(t.elapsed() < Duration::from_millis(100));
}
