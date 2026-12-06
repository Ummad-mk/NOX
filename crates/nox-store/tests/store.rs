use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use nox_protocol::{EventPayload, NewEvent};
use nox_store::{Store, StoreError};

struct TempProject(PathBuf);

impl TempProject {
    fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("nox-store-test-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn nox_dir(&self) -> PathBuf {
        self.0.join(".nox")
    }
}

impl Drop for TempProject {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn ev(run: i64, n: u64) -> NewEvent {
    NewEvent::new(
        run,
        format!("2026-01-01T00:00:00.{n:03}Z"),
        EventPayload::RunResumed {
            reason: format!("test {n}"),
        },
    )
}

#[test]
fn append_read_and_seq_ordering() {
    let mut store = Store::open_memory().unwrap();
    let seqs = store
        .append(vec![ev(1, 0), ev(1, 1).with_task("T1").with_attempt(1)])
        .unwrap();
    assert_eq!(seqs.len(), 2);
    assert!(seqs[0] < seqs[1]);
    assert_eq!(store.last_seq(1).unwrap(), seqs[1]);
    assert_eq!(store.event_count(1).unwrap(), 2);

    let all = store.events_since(1, 0, 10).unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[1].task_id.as_deref(), Some("T1"));
    assert_eq!(all[1].attempt, Some(1));
    assert_eq!(all[0].kind, "RunResumed");

    let page = store.events_since(1, all[0].seq, 1).unwrap();
    assert_eq!(page.len(), 1);
    assert_eq!(page[0].seq, all[1].seq);

    assert!(store.events_since(1, 0, 0).unwrap().is_empty());
}

#[test]
fn unknown_payload_roundtrips() {
    let mut store = Store::open_memory().unwrap();
    let raw = serde_json::json!({"kind": "future_kind", "extra": [1, 2]});
    let seq = store
        .append(vec![NewEvent::new(
            7,
            "2026-01-01T00:00:00.000Z",
            EventPayload::Unknown { raw: raw.clone() },
        )])
        .unwrap()[0];

    let events = store.events_since(7, 0, 10).unwrap();
    assert_eq!(events[0].seq, seq);
    assert_eq!(events[0].kind, "future_kind");
    assert_eq!(events[0].payload, EventPayload::Unknown { raw });
}

#[test]
fn snapshots_keep_last_five() {
    let mut store = Store::open_memory().unwrap();
    for seq in 1..=7 {
        store
            .save_snapshot(1, seq, &format!("{{\"seq\":{seq}}}"))
            .unwrap();
    }
    let (seq, state) = store.latest_snapshot(1).unwrap().unwrap();
    assert_eq!(seq, 7);
    assert_eq!(state, "{\"seq\":7}");
    assert!(store.latest_snapshot(2).unwrap().is_none());
}

#[test]
fn artifacts_roundtrip_idempotent_and_verify() {
    let project = TempProject::new();
    let mut store = Store::open_write(project.nox_dir()).unwrap();

    let hash = store.put_artifact(b"hello nox", "text").unwrap();
    assert_eq!(hash.len(), 64);
    assert_eq!(store.put_artifact(b"hello nox", "text").unwrap(), hash);
    assert!(store.artifact_exists(&hash));
    assert_eq!(store.get_artifact(&hash).unwrap(), b"hello nox");

    // corrupt the blob on disk -> ARTIFACT_CORRUPT
    let path = project
        .nox_dir()
        .join("artifacts")
        .join(&hash[0..2])
        .join(&hash[2..]);
    assert!(path.exists());
    std::fs::write(&path, b"tampered").unwrap();
    let err = store.get_artifact(&hash).unwrap_err();
    assert!(err.is_artifact_corrupt(), "got {err}");
}

#[test]
fn gc_evicts_lru_and_keeps_pinned() {
    let project = TempProject::new();
    let mut store = Store::open_write(project.nox_dir()).unwrap();

    let mut hashes = Vec::new();
    for i in 0..3u8 {
        hashes.push(store.put_artifact(&[i; 10], "test").unwrap());
        // distinct last_used_at (millisecond precision in SQLite's strftime)
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    store.pin_artifact(&hashes[2], true).unwrap();

    // unpinned A+B = 20 bytes, budget 10 -> evict the least recently used (A)
    let report = store.gc_artifacts(10).unwrap();
    assert_eq!(report.evicted, 1);
    assert_eq!(report.freed_bytes, 10);
    assert!(!store.artifact_exists(&hashes[0]));
    assert!(store.artifact_exists(&hashes[1]));
    assert!(store.artifact_exists(&hashes[2]));

    // pinned blob is never part of the budget
    let report = store.gc_artifacts(u64::MAX).unwrap();
    assert_eq!(report.evicted, 0);
    assert!(store.artifact_exists(&hashes[2]));
}

#[test]
fn single_writer_lock_and_read_only_reads() {
    let project = TempProject::new();
    let mut writer = Store::open_write(project.nox_dir()).unwrap();
    writer.append(vec![ev(1, 0)]).unwrap();
    writer.flush().unwrap();

    let err = Store::open_write(project.nox_dir()).unwrap_err();
    assert!(err.is_locked(), "got {err}");
    assert!(matches!(err, StoreError::Locked(_)));

    let mut reader = Store::open_read(project.nox_dir()).unwrap();
    assert!(!reader.is_writer());
    assert_eq!(reader.events_since(1, 0, 10).unwrap().len(), 1);
    assert!(matches!(
        reader.append(vec![ev(1, 1)]),
        Err(StoreError::ReadOnly)
    ));
    assert!(matches!(reader.flush(), Err(StoreError::ReadOnly)));
}

#[test]
fn dropping_writer_releases_lock() {
    let project = TempProject::new();
    drop(Store::open_write(project.nox_dir()).unwrap());
    let mut again = Store::open_write(project.nox_dir()).unwrap();
    again.append(vec![ev(1, 0)]).unwrap();
    assert_eq!(again.schema_version().unwrap(), nox_store::SCHEMA_VERSION);
    assert_eq!(again.integrity_check().unwrap(), "ok");
}

#[test]
fn rebuild_projections_skeleton_keeps_events() {
    let mut store = Store::open_memory().unwrap();
    store.append(vec![ev(1, 0), ev(1, 1)]).unwrap();
    store.rebuild_projections().unwrap();
    assert_eq!(store.event_count(1).unwrap(), 2);
    assert!(store.latest_run().unwrap().is_none());
    assert_eq!(store.integrity_check().unwrap(), "ok");
}

#[test]
fn fts5_is_available_in_bundled_sqlite() {
    Store::probe_fts5().unwrap();
}

#[test]
fn open_read_missing_db_is_not_found() {
    let project = TempProject::new();
    let err = Store::open_read(project.nox_dir()).unwrap_err();
    assert!(matches!(err, StoreError::NotFound(_)), "got {err}");
}
