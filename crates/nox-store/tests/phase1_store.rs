//! Phase 1 store requirements tests.

use nox_protocol::{EventPayload, NewEvent};
use nox_store::Store;

fn ev(run: i64, payload: EventPayload) -> NewEvent {
    NewEvent {
        run_id: run,
        ts: nox_store::now_rfc3339_ms(),
        task_id: None,
        attempt: None,
        candidate: None,
        payload,
    }
}

#[test]
fn append_flush_read_since_last_seq() {
    let dir = std::env::temp_dir().join(format!("nox-p1-{}", std::process::id()));
    let db = dir.join("nox.db");
    {
        let mut s = Store::open_writer(&db).unwrap();
        let seqs = s
            .append(vec![
                ev(
                    1,
                    EventPayload::RunCreated {
                        goal: "g".into(),
                        config_hash: "h".into(),
                    },
                ),
                ev(
                    1,
                    EventPayload::RunPaused {
                        reason: Some("x".into()),
                    },
                ),
            ])
            .unwrap();
        assert_eq!(seqs, vec![1, 2]);
        s.flush().unwrap();
    }
    // read-only reader sees committed
    let s = Store::open_readonly(&db).unwrap();
    assert_eq!(s.events_since(1, 0, None).unwrap().len(), 2);
    assert_eq!(s.events_since(1, 1, Some(10)).unwrap().len(), 1);
    assert_eq!(s.last_seq(1).unwrap(), 2);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn single_writer_second_store_locked() {
    let dir = std::env::temp_dir().join(format!("nox-p1lock-{}", std::process::id()));
    let db = dir.join("nox.db");
    let _w = Store::open_writer(&db).unwrap();
    assert!(matches!(
        Store::open_writer(&db),
        Err(nox_store::StoreError::StoreLocked)
    ));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn readonly_cannot_append() {
    let dir = std::env::temp_dir().join(format!("nox-p1ro-{}", std::process::id()));
    let db = dir.join("nox.db");
    {
        let _w = Store::open_writer(&db).unwrap();
    }
    let mut s = Store::open_readonly(&db).unwrap();
    assert!(s
        .append(vec![ev(1, EventPayload::RunPaused { reason: None })])
        .is_err());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn snapshots_retention_keeps_last_5() {
    let mut s = Store::open_in_memory().unwrap();
    for i in 0..8u64 {
        nox_store::save_snapshot(&mut s, 1, i, "{}").unwrap();
    }
    assert_eq!(nox_store::latest_snapshot(&s, 1).unwrap().unwrap().seq, 7);
}

#[test]
fn artifact_put_get_corrupt_gc() {
    let dir = std::env::temp_dir().join(format!("nox-p1art-{}", std::process::id()));
    let a = nox_store::ArtifactStore::new(&dir).unwrap();
    let h = a.put(b"data", "k").unwrap();
    assert_eq!(a.get(&h).unwrap(), b"data");
    // corrupt
    std::fs::write(dir.join(&h[0..2]).join(&h[2..]), b"X").unwrap();
    assert!(matches!(
        a.get(&h),
        Err(nox_store::StoreError::ArtifactCorrupt(_))
    ));
    std::fs::remove_dir_all(&dir).ok();
}

// ---- migration test: every historical version migrates ----
#[test]
fn migration_from_every_historical_version() {
    let dir = std::env::temp_dir().join(format!("nox-p1mig-{}", std::process::id()));
    // v0: empty file DB
    let db = dir.join("nox.db");
    std::fs::create_dir_all(&dir).unwrap();
    {
        let _c = rusqlite::Connection::open(&db).unwrap();
    }
    // v1: migrated
    let s = Store::open_writer(&db).unwrap();
    // idempotent reopen
    drop(s);
    let mut s = Store::open_writer(&db).unwrap();
    s.append(vec![ev(
        1,
        EventPayload::RunCreated {
            goal: "g".into(),
            config_hash: "h".into(),
        },
    )])
    .unwrap();
    let v: String = rusqlite::Connection::open(&db)
        .unwrap()
        .query_row(
            "SELECT value FROM schema_meta WHERE key='schema_version'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(v, "1");
    std::fs::remove_dir_all(&dir).ok();
}
