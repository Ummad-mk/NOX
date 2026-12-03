//! Crash test: write events in a child process, kill it mid-write, reopen, verify no corruption + monotonic seq.
//! Child mode triggered by env `NOX_CRASH_CHILD=1`.

use nox_protocol::{EventPayload, NewEvent};

fn ev(run: i64, n: i64) -> NewEvent {
    NewEvent {
        run_id: run,
        ts: format!("2026-12-03T00:00:{n:02}.000Z"),
        task_id: None,
        attempt: None,
        candidate: None,
        payload: EventPayload::RunCreated {
            goal: format!("g{n}"),
            config_hash: "h".into(),
        },
    }
}

fn main_child() -> ! {
    let db = std::env::var("NOX_CRASH_DB").unwrap();
    let mut s = nox_store::Store::open_writer(&db).unwrap();
    // commit some events
    s.append((1..=5).map(|n| ev(1, n)).collect()).unwrap();
    s.flush().unwrap();
    // now start a big uncommitted... (append commits; kill mid-way)
    let big: Vec<NewEvent> = (6..=200).map(|n| ev(1, n)).collect();
    // split into batches; kill between
    for chunk in big.chunks(10) {
        let _ = s.append(chunk.to_vec());
    }
    // abrupt kill mid-write
    std::process::abort();
}

#[test]
fn kill_mid_write_no_corruption_monotonic_seq() {
    if std::env::var("NOX_CRASH_CHILD").is_ok() {
        main_child();
    }
    let dir = std::env::temp_dir().join(format!("nox-crash-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("nox.db");

    let exe = std::env::current_exe().unwrap();
    let mut child = std::process::Command::new(exe)
        .args([
            "kill_mid_write_no_corruption_monotonic_seq",
            "--exact",
            "--nocapture",
        ])
        .env("NOX_CRASH_CHILD", "1")
        .env("NOX_CRASH_DB", &db)
        .spawn()
        .unwrap();
    let _ = child.wait(); // killed by abort

    // reopen; no corruption; monotonic seq
    let s = nox_store::Store::open_writer(&db).unwrap();
    let events = s.events_since(1, 0, None).unwrap();
    assert!(
        events.len() >= 5,
        "at least committed events survive, got {}",
        events.len()
    );
    let mut prev = 0u64;
    for e in &events {
        assert!(e.seq > prev, "monotonic seq");
        prev = e.seq;
    }
    // can append after recovery
    let mut s = s;
    let next = s.append(vec![ev(1, 999)]).unwrap()[0];
    assert!(next > prev);
    std::fs::remove_dir_all(&dir).ok();
}
