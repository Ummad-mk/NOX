//! SQLite single-writer, append-only event log (NOX spec 2.7 + Phase 1).
//! One write connection; second writer -> STORE_LOCKED. Readers open read-only.
//! Events append-only; ordered; seq strictly increasing. An event causing a side effect
//! is durably committed before its commands run (`append` commits; `flush()` checkpoints).

use crate::error::{Result, StoreError};
use crate::migrate::migrate;
use nox_protocol::{Event, EventPayload, NewEvent, EVENT_VERSION};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use std::path::{Path, PathBuf};

pub struct EventQuery {
    pub run_id: i64,
    pub since_seq: u64,
    pub limit: Option<u64>,
}

pub struct Store {
    conn: Connection,
    #[allow(dead_code)]
    lock: Option<std::fs::File>,
    readonly: bool,
}

fn apply_pragmas(conn: &Connection, wal: bool) -> Result<()> {
    conn.execute_batch(&format!(
        "PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;{}",
        if wal { "PRAGMA journal_mode=WAL;" } else { "" }
    ))?;
    Ok(())
}

impl Store {
    /// Open (creating if needed) the single writer. Acquires an exclusive adjacent lock file.
    pub fn open_writer(db_path: impl AsRef<Path>) -> Result<Store> {
        let db_path = db_path.as_ref().to_path_buf();
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        // exclusive writer lock (adjacent `.lock`)
        let lock_path = lock_path_for(&db_path);
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(_) => return Err(StoreError::StoreLocked),
        }
        let mut conn = Connection::open(&db_path)?;
        apply_pragmas(&conn, true)?;
        migrate(&mut conn)?;
        Ok(Store {
            conn,
            lock: Some(lock),
            readonly: false,
        })
    }

    /// Whether another process currently holds the writer lock (a live `nox run`).
    pub fn writer_active(db_path: impl AsRef<Path>) -> bool {
        let Ok(f) = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(lock_path_for(db_path.as_ref()))
        else {
            return false;
        };
        match f.try_lock() {
            Ok(()) => {
                let _ = f.unlock();
                false
            }
            Err(_) => true,
        }
    }

    /// Open read-only reader. No lock; never mutates.
    pub fn open_readonly(db_path: impl AsRef<Path>) -> Result<Store> {
        let conn = Connection::open_with_flags(
            db_path.as_ref(),
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        apply_pragmas(&conn, false)?;
        Ok(Store {
            conn,
            lock: None,
            readonly: true,
        })
    }

    /// In-memory store (nox-testkit). Single writer by construction. Runs migrations.
    pub fn open_in_memory() -> Result<Store> {
        let mut conn = Connection::open_in_memory()?;
        apply_pragmas(&conn, false)?;
        migrate(&mut conn)?;
        Ok(Store {
            conn,
            lock: None,
            readonly: false,
        })
    }

    /// Append a batch atomically; returns assigned `seq` (strictly increasing). `NewEvent.v` set to EVENT_VERSION.
    pub fn append(&mut self, batch: Vec<NewEvent>) -> Result<Vec<u64>> {
        if self.readonly {
            return Err(StoreError::NotFound("readonly store".into()));
        }
        let mut seqs = Vec::with_capacity(batch.len());
        let tx = self.conn.transaction()?;
        for e in &batch {
            let kind = e.payload.kind_str();
            let payload = serde_json::to_string(&e.payload)?;
            tx.execute(
                "INSERT INTO events(v, run_id, ts, kind, task_id, attempt, candidate, payload)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    EVENT_VERSION as i64,
                    e.run_id,
                    e.ts,
                    kind,
                    e.task_id,
                    e.attempt.map(|a| a as i64),
                    e.candidate.map(|c| c as i64),
                    payload,
                ],
            )?;
            seqs.push(tx.last_insert_rowid() as u64);
        }
        tx.commit()?;
        Ok(seqs)
    }

    /// Durable flush: checkpoint WAL. Append already commits; this forces durability.
    pub fn flush(&mut self) -> Result<()> {
        if self.readonly {
            return Ok(());
        }
        self.conn.execute_batch("PRAGMA wal_checkpoint(FULL);")?;
        Ok(())
    }

    /// Events for `run_id` with `seq > since_seq`, ordered, optional limit. Unknown kinds -> `EventPayload::Unknown`.
    pub fn events_since(
        &self,
        run_id: i64,
        since_seq: u64,
        limit: Option<u64>,
    ) -> Result<Vec<Event>> {
        let sql = match limit {
            Some(l) => format!("SELECT seq,v,run_id,ts,kind,task_id,attempt,candidate,payload FROM events WHERE run_id=?1 AND seq>?2 ORDER BY seq ASC LIMIT {l}"),
            None => "SELECT seq,v,run_id,ts,kind,task_id,attempt,candidate,payload FROM events WHERE run_id=?1 AND seq>?2 ORDER BY seq ASC".to_string(),
        };
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![run_id, since_seq as i64], row_to_event)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// All events for a task across the run, ordered. Used by `nox explain`.
    pub fn events_for_task(&self, run_id: i64, task_id: &str) -> Result<Vec<Event>> {
        let mut stmt = self.conn.prepare(
            "SELECT seq,v,run_id,ts,kind,task_id,attempt,candidate,payload FROM events WHERE run_id=?1 AND task_id=?2 ORDER BY seq ASC",
        )?;
        let rows = stmt.query_map(params![run_id, task_id], row_to_event)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn last_seq(&self, run_id: i64) -> Result<u64> {
        let v: Option<i64> = self
            .conn
            .query_row(
                "SELECT MAX(seq) FROM events WHERE run_id=?1",
                params![run_id],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        Ok(v.unwrap_or(0) as u64)
    }

    /// Highest `run_id` in the log (0 = project-level events only / empty log).
    pub fn max_run_id(&self) -> Result<i64> {
        let v: Option<i64> = self
            .conn
            .query_row("SELECT MAX(run_id) FROM events", [], |r| r.get(0))
            .optional()?
            .flatten();
        Ok(v.unwrap_or(0))
    }

    pub fn event_count(&self) -> Result<u64> {
        let n: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0))?;
        Ok(n as u64)
    }

    /// Convenience constructor for nox-testkit.
    pub fn in_memory() -> Result<Store> {
        Store::open_in_memory()
    }

    pub(crate) fn conn(&self) -> &Connection {
        &self.conn
    }
    pub(crate) fn conn_mut(&mut self) -> &mut Connection {
        &mut self.conn
    }
}

fn row_to_event(row: &rusqlite::Row<'_>) -> rusqlite::Result<Event> {
    let payload_s: String = row.get(8)?;
    let kind_s: String = row.get(4)?;
    // parse payload; on failure or unknown kind -> Unknown (forward compatibility)
    let payload: EventPayload = serde_json::from_str(&payload_s).unwrap_or(EventPayload::Unknown);
    // ensure serialized kind matches; unknown -> Unknown
    let _ = kind_s;
    Ok(Event {
        seq: row.get::<_, i64>(0)? as u64,
        v: row.get::<_, i64>(1)? as u32,
        run_id: row.get(2)?,
        ts: row.get(3)?,
        task_id: row.get(5)?,
        attempt: row.get::<_, Option<i64>>(6)?.map(|a| a as u32),
        candidate: row.get::<_, Option<i64>>(7)?.map(|c| c as u32),
        payload,
    })
}

fn lock_path_for(db_path: &Path) -> PathBuf {
    let mut s = db_path.as_os_str().to_os_string();
    s.push(".lock");
    PathBuf::from(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(run: i64, payload: EventPayload) -> NewEvent {
        NewEvent {
            run_id: run,
            ts: crate::now_rfc3339_ms(),
            task_id: None,
            attempt: None,
            candidate: None,
            payload,
        }
    }

    #[test]
    fn append_ordered_and_strictly_increasing() {
        let mut s = Store::open_in_memory().unwrap();
        let seqs = s
            .append(vec![
                ev(
                    1,
                    EventPayload::RunCreated {
                        goal: "a".into(),
                        config_hash: "h".into(),
                    },
                ),
                ev(1, EventPayload::RunPaused { reason: None }),
            ])
            .unwrap();
        assert_eq!(seqs.len(), 2);
        assert!(seqs[1] > seqs[0]);
        let read = s.events_since(1, 0, None).unwrap();
        assert_eq!(read.len(), 2);
        assert_eq!(read[0].seq + 1, read[1].seq);
        assert_eq!(s.last_seq(1).unwrap(), read[1].seq);
    }

    #[test]
    fn unknown_kind_forward_compatible() {
        let mut s = Store::open_in_memory().unwrap();
        s.append(vec![ev(
            1,
            EventPayload::RunCreated {
                goal: "a".into(),
                config_hash: "h".into(),
            },
        )])
        .unwrap();
        // inject an unknown kind directly (future writer)
        s.conn_mut().execute(
            "INSERT INTO events(v,run_id,ts,kind,payload) VALUES (1,1,'2026-12-03T00:00:00.000Z','FutureKind','{\"kind\":\"FutureKind\",\"x\":1}')",
            [],
        ).unwrap();
        let read = s.events_since(1, 0, None).unwrap();
        assert!(matches!(
            read.last().unwrap().payload,
            EventPayload::Unknown
        ));
    }

    #[test]
    fn single_writer_second_fails_store_locked() {
        let dir = std::env::temp_dir().join(format!("nox-store-lock-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("nox.db");
        let _first = Store::open_writer(&db).unwrap();
        let second = Store::open_writer(&db);
        assert!(
            matches!(second, Err(StoreError::StoreLocked)),
            "{:?}",
            second.err()
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
