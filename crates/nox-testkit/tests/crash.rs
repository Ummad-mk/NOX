use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nox_store::Store;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("nox-crash-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Kill a child mid-write, reopen the DB and verify integrity + monotonic seq.
#[test]
fn kill_mid_write_then_reopen_is_consistent() {
    let project = TempDir::new();
    let nox_dir = project.0.join(".nox");

    let mut child = Command::new(env!("CARGO_BIN_EXE_crash-writer"))
        .arg(&nox_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn crash-writer");

    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert_eq!(line.trim(), "ready");

    std::thread::sleep(Duration::from_millis(150));
    child.kill().expect("kill child");
    child.wait().expect("reap child");

    let mut store = Store::open_write(&nox_dir).expect("reopen after kill");
    assert_eq!(store.integrity_check().unwrap(), "ok");
    let last = store.last_seq(1).unwrap();
    assert!(last >= 1, "expected at least one committed event");

    let events = store.events_since(1, 0, last).unwrap();
    assert_eq!(events.len() as u64, store.event_count(1).unwrap());
    for pair in events.windows(2) {
        assert!(pair[0].seq < pair[1].seq, "seq must strictly increase");
    }
    assert!(events
        .iter()
        .all(|event| event.kind == "RunResumed" && event.run_id == 1));

    // Store still accepts writes after recovery.
    store
        .append(vec![nox_protocol::NewEvent::new(
            1,
            "2026-01-01T00:00:00.000Z",
            nox_protocol::EventPayload::RunResumed {
                reason: "after recovery".into(),
            },
        )])
        .unwrap();
    assert!(store.last_seq(1).unwrap() > last);
}
