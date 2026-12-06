//! Phase 1 performance gates (spec 2.12 requirement 8). Run with:
//! `cargo test --release -p nox-store --test perf -- --ignored --nocapture`
//! and via `scripts/perf.sh`. Numbers are recorded in DECISIONS.md.

use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use nox_protocol::{EventPayload, NewEvent};
use nox_store::Store;

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("nox-perf-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn nox_dir(&self) -> PathBuf {
        self.0.join(".nox")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn ev(n: u64) -> NewEvent {
    NewEvent::new(
        1,
        "2026-01-01T00:00:00.000Z",
        EventPayload::RunResumed {
            reason: format!("perf {n}"),
        },
    )
}

#[test]
#[ignore = "performance gate; run in release mode"]
fn append_100k_events_under_5s() {
    let project = TempDir::new("append");
    let mut store = Store::open_write(project.nox_dir()).unwrap();

    let start = Instant::now();
    for batch in 0..200u64 {
        let events = (0..500).map(|i| ev(batch * 500 + i)).collect();
        store.append(events).unwrap();
    }
    store.flush().unwrap();
    let elapsed = start.elapsed();

    assert_eq!(store.event_count(1).unwrap(), 100_000);
    println!("append 100k events: {elapsed:?}");
    assert!(
        elapsed <= Duration::from_secs(5),
        "append 100k events took {elapsed:?} (gate: 5 s)"
    );
}

#[test]
#[ignore = "performance gate; run in release mode"]
fn read_100k_events_under_2s() {
    let project = TempDir::new("read");
    let mut store = Store::open_write(project.nox_dir()).unwrap();
    for batch in 0..200u64 {
        let events = (0..500).map(|i| ev(batch * 500 + i)).collect();
        store.append(events).unwrap();
    }
    store.flush().unwrap();

    let start = Instant::now();
    let mut seen = 0u64;
    let mut cursor = 0u64;
    loop {
        let page = store.events_since(1, cursor, 1_000).unwrap();
        if page.is_empty() {
            break;
        }
        seen += page.len() as u64;
        cursor = page.last().unwrap().seq;
    }
    let elapsed = start.elapsed();

    assert_eq!(seen, 100_000);
    println!("read 100k events: {elapsed:?}");
    assert!(
        elapsed <= Duration::from_secs(2),
        "read 100k events took {elapsed:?} (gate: 2 s)"
    );
}

#[test]
#[ignore = "performance gate; run in release mode"]
fn p99_durable_append_under_5ms() {
    let project = TempDir::new("durable");
    let mut store = Store::open_write(project.nox_dir()).unwrap();

    // Warm up the WAL and statement cache.
    for i in 0..1100u64 {
        store.append(vec![ev(i)]).unwrap();
        store.flush().unwrap();
    }

    let mut samples = Vec::with_capacity(500);
    for i in 0..500u64 {
        let start = Instant::now();
        store.append(vec![ev(i)]).unwrap();
        store.flush().unwrap();
        samples.push(start.elapsed());
    }
    samples.sort();
    let p99 = samples[samples.len() * 99 / 100];
    let p50 = samples[samples.len() / 2];
    println!("durable append p50 {p50:?}, p99 {p99:?}");
    assert!(
        p99 <= Duration::from_millis(5),
        "durable append p99 {p99:?} (gate: 5 ms)"
    );
}
