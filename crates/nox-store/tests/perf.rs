//! Phase 1 performance gates (release mode; run in CI as `#[ignore]` + `scripts/perf.sh`).
//! Record actual numbers in DECISIONS.md. (NOX spec Phase 1 req 8.)

use nox_protocol::{EventPayload, NewEvent};

fn ev(run: i64, n: i64) -> NewEvent {
    NewEvent {
        run_id: run,
        ts: "2026-12-03T00:00:00.000Z".into(),
        task_id: None,
        attempt: None,
        candidate: None,
        payload: EventPayload::RunCreated {
            goal: format!("g{n}"),
            config_hash: "h".into(),
        },
    }
}

#[test]
#[ignore = "perf gate; run in release via scripts/perf.sh"]
fn append_100k_batches_le_5s_read_le_2s_p99_durable_le_5ms() {
    let dir = std::env::temp_dir().join(format!("nox-perf-{}", std::process::id()));
    let db = dir.join("nox.db");
    let mut s = nox_store::Store::open_writer(&db).unwrap();

    // 100k events in batches of 64
    let start = std::time::Instant::now();
    let mut n = 0i64;
    while n < 100_000 {
        let batch: Vec<NewEvent> = (n..(n + 64).min(100_000)).map(|i| ev(1, i)).collect();
        s.append(batch).unwrap();
        n += 64;
    }
    let append_s = start.elapsed().as_secs_f64();
    assert!(append_s <= 5.0, "100k batched append took {append_s}s > 5s");

    // read back <= 2s
    let start = std::time::Instant::now();
    let read = s.events_since(1, 0, None).unwrap();
    let read_s = start.elapsed().as_secs_f64();
    assert_eq!(read.len(), 100_000);
    assert!(read_s <= 2.0, "read 100k took {read_s}s > 2s");

    // p99 single-event durable append <= 5ms
    let mut samples = Vec::with_capacity(200);
    for i in 0..200i64 {
        let t = std::time::Instant::now();
        s.append(vec![ev(1, 1_000_000 + i)]).unwrap();
        s.flush().unwrap();
        samples.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p99 = samples[(samples.len() as f64 * 0.99) as usize - 1];
    assert!(p99 <= 5.0, "p99 durable append {p99}ms > 5ms");

    println!("PERF append_100k_s={append_s:.3} read_100k_s={read_s:.3} p99_durable_ms={p99:.3}");
    std::fs::remove_dir_all(&dir).ok();
}
