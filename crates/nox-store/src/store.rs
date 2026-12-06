//! SQLite store: single writer, append-only event log, snapshots, artifact
//! store and projection rebuild (spec 2.7 + Phase 1 requirements).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nox_protocol::{Event, EventPayload, NewEvent};
use rusqlite::{params, Connection, ErrorCode, OpenFlags};

use crate::error::StoreError;
use crate::migrations::{self, SCHEMA_VERSION};
use crate::projections::{self, PROJECTION_TABLES};

const SNAPSHOT_RETENTION: i64 = 5;
const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%fZ','now')";

/// Result of [`Store::gc_artifacts`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GcReport {
    pub evicted: u64,
    pub freed_bytes: u64,
}

/// Latest run projection row (used by `nox status`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunSummary {
    pub run_id: i64,
    pub goal: Option<String>,
    pub status: Option<String>,
    pub created_at: Option<String>,
    pub integration_branch: Option<String>,
}

/// Removes a temporary directory on drop (stand-in for the `tempfile` crate,
/// which is not available offline in this environment).
#[derive(Debug)]
struct TempRoot(PathBuf);

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A NOX store handle. Writers hold an exclusive cross-process lock; readers
/// open the same database read-only.
#[derive(Debug)]
pub struct Store {
    conn: Connection,
    writer: bool,
    root: Option<PathBuf>,
    _lock: Option<Connection>,
    _temp_root: Option<TempRoot>,
}

impl Store {
    /// Open (creating if needed) the writer handle for a project's `.nox/` dir.
    ///
    /// A second writer in this or another process fails with
    /// [`StoreError::Locked`] (`STORE_LOCKED`).
    pub fn open_write(root: impl AsRef<Path>) -> Result<Self, StoreError> {
        let root = root.as_ref().to_path_buf();
        std::fs::create_dir_all(root.join("artifacts"))?;
        let lock = acquire_writer_lock(&root)?;
        let mut conn = Connection::open(root.join("nox.db"))?;
        apply_pragmas(&conn, true)?;
        migrations::migrate(&mut conn)?;
        Ok(Self {
            conn,
            writer: true,
            root: Some(root),
            _lock: Some(lock),
            _temp_root: None,
        })
    }

    /// Open a read-only connection (for `status`, TUI, doctor).
    pub fn open_read(root: impl AsRef<Path>) -> Result<Self, StoreError> {
        let root = root.as_ref().to_path_buf();
        let db = root.join("nox.db");
        if !db.exists() {
            return Err(StoreError::NotFound(db));
        }
        let conn = Connection::open_with_flags(
            &db,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(Duration::from_millis(5000))?;
        conn.execute_batch("PRAGMA foreign_keys=ON;")?;
        let version = migrations::current_version(&conn)?;
        if version > SCHEMA_VERSION {
            return Err(StoreError::SchemaTooNew {
                found: version,
                supported: SCHEMA_VERSION,
            });
        }
        Ok(Self {
            conn,
            writer: false,
            root: Some(root),
            _lock: None,
            _temp_root: None,
        })
    }

    /// In-memory store with a temporary artifact directory (tests/testkit).
    pub fn open_memory() -> Result<Self, StoreError> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let dir = std::env::temp_dir().join(format!("nox-mem-{}-{}", std::process::id(), nanos));
        std::fs::create_dir_all(dir.join("artifacts"))?;
        let mut conn = Connection::open_in_memory()?;
        apply_pragmas(&conn, false)?;
        migrations::migrate(&mut conn)?;
        Ok(Self {
            conn,
            writer: true,
            root: Some(dir.clone()),
            _lock: None,
            _temp_root: Some(TempRoot(dir)),
        })
    }

    pub fn is_writer(&self) -> bool {
        self.writer
    }

    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    pub fn schema_version(&self) -> Result<i64, StoreError> {
        migrations::current_version(&self.conn)
    }

    /// Append a batch in one transaction; returns the assigned seqs in order.
    pub fn append(&mut self, batch: Vec<NewEvent>) -> Result<Vec<u64>, StoreError> {
        self.ensure_writer()?;
        if batch.is_empty() {
            return Ok(Vec::new());
        }
        let tx = self.conn.transaction()?;
        let mut seqs = Vec::with_capacity(batch.len());
        {
            let mut stmt = tx.prepare(
                "INSERT INTO events(v, run_id, ts, kind, task_id, attempt, candidate, payload)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?;
            for ev in batch {
                let payload = serde_json::to_string(&ev.payload)?;
                stmt.execute(params![
                    ev.v,
                    ev.run_id,
                    ev.ts,
                    ev.kind(),
                    ev.task_id,
                    ev.attempt,
                    ev.candidate,
                    payload
                ])?;
                seqs.push(tx.last_insert_rowid() as u64);
            }
        }
        tx.commit()?;
        Ok(seqs)
    }

    /// Force the WAL into the database file and fsync it (durable point).
    pub fn flush(&mut self) -> Result<(), StoreError> {
        self.ensure_writer()?;
        self.conn
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        Ok(())
    }

    /// Events for a run with `seq > after_seq`, oldest first.
    pub fn events_since(
        &self,
        run_id: i64,
        after_seq: u64,
        limit: u64,
    ) -> Result<Vec<Event>, StoreError> {
        let limit = limit.min(i64::MAX as u64) as i64;
        let mut stmt = self.conn.prepare(
            "SELECT seq, v, ts, kind, task_id, attempt, candidate, payload
             FROM events WHERE run_id = ?1 AND seq > ?2 ORDER BY seq LIMIT ?3",
        )?;
        let mut rows = stmt.query(params![run_id, after_seq as i64, limit])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let seq: i64 = row.get(0)?;
            let v: i64 = row.get(1)?;
            let ts: String = row.get(2)?;
            let kind: String = row.get(3)?;
            let task_id: Option<String> = row.get(4)?;
            let attempt: Option<i64> = row.get(5)?;
            let candidate: Option<i64> = row.get(6)?;
            let payload_json: String = row.get(7)?;
            let payload: EventPayload = serde_json::from_str(&payload_json)?;
            out.push(Event {
                seq: seq as u64,
                v: v as u32,
                run_id,
                ts,
                kind,
                task_id,
                attempt: attempt.map(|a| a as u32),
                candidate: candidate.map(|c| c as u32),
                payload,
            });
        }
        Ok(out)
    }

    pub fn last_seq(&self, run_id: i64) -> Result<u64, StoreError> {
        let seq: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(seq), 0) FROM events WHERE run_id = ?1",
            params![run_id],
            |r| r.get(0),
        )?;
        Ok(seq as u64)
    }

    pub fn event_count(&self, run_id: i64) -> Result<u64, StoreError> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM events WHERE run_id = ?1",
            params![run_id],
            |r| r.get(0),
        )?;
        Ok(n as u64)
    }

    pub fn save_snapshot(
        &mut self,
        run_id: i64,
        seq: u64,
        state_json: &str,
    ) -> Result<(), StoreError> {
        self.ensure_writer()?;
        self.conn.execute(
            &format!(
                "INSERT INTO snapshots(run_id, seq, state_json, created_at)
                 VALUES (?1, ?2, ?3, {NOW})
                 ON CONFLICT(run_id, seq) DO UPDATE SET state_json = excluded.state_json"
            ),
            params![run_id, seq as i64, state_json],
        )?;
        self.conn.execute(
            "DELETE FROM snapshots WHERE run_id = ?1 AND seq NOT IN
             (SELECT seq FROM snapshots WHERE run_id = ?1 ORDER BY seq DESC LIMIT ?2)",
            params![run_id, SNAPSHOT_RETENTION],
        )?;
        Ok(())
    }

    pub fn latest_snapshot(&self, run_id: i64) -> Result<Option<(u64, String)>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT seq, state_json FROM snapshots WHERE run_id = ?1 ORDER BY seq DESC LIMIT 1",
        )?;
        let mut rows = stmt.query(params![run_id])?;
        if let Some(row) = rows.next()? {
            let seq: i64 = row.get(0)?;
            Ok(Some((seq as u64, row.get(1)?)))
        } else {
            Ok(None)
        }
    }

    /// Newest run from the projection table, if any.
    pub fn latest_run(&self) -> Result<Option<RunSummary>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT run_id, goal, status, created_at, integration_branch
             FROM runs ORDER BY run_id DESC LIMIT 1",
        )?;
        let mut rows = stmt.query([])?;
        match rows.next()? {
            Some(row) => Ok(Some(run_from_row(row)?)),
            None => Ok(None),
        }
    }

    /// A specific run from the projection table.
    pub fn run(&self, run_id: i64) -> Result<Option<RunSummary>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT run_id, goal, status, created_at, integration_branch
             FROM runs WHERE run_id = ?1",
        )?;
        let mut rows = stmt.query(params![run_id])?;
        match rows.next()? {
            Some(row) => Ok(Some(run_from_row(row)?)),
            None => Ok(None),
        }
    }

    /// Task counts per status for a run (projection-backed).
    pub fn task_status_counts(
        &self,
        run_id: i64,
    ) -> Result<std::collections::BTreeMap<String, u64>, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT status, COUNT(*) FROM tasks WHERE run_id = ?1 GROUP BY status")?;
        let rows = stmt.query_map(params![run_id], |r| {
            Ok((r.get::<_, Option<String>>(0)?, r.get::<_, i64>(1)?))
        })?;
        let mut counts = std::collections::BTreeMap::new();
        for row in rows {
            let (status, count) = row?;
            counts.insert(
                status.unwrap_or_else(|| "unknown".to_string()),
                count as u64,
            );
        }
        Ok(counts)
    }

    /// Content-addressed blob write; returns the blake3 hex hash.
    pub fn put_artifact(&mut self, bytes: &[u8], kind: &str) -> Result<String, StoreError> {
        self.ensure_writer()?;
        let hash = blake3::hash(bytes).to_hex().to_string();
        let dir = self.artifact_dir()?.join(&hash[0..2]);
        let path = dir.join(&hash[2..]);
        if !path.exists() {
            std::fs::create_dir_all(&dir)?;
            let tmp = dir.join(format!(".tmp-{}-{}", &hash[2..], std::process::id()));
            {
                let mut file = std::fs::File::create(&tmp)?;
                file.write_all(bytes)?;
                file.sync_all()?;
            }
            if let Err(e) = std::fs::rename(&tmp, &path) {
                let _ = std::fs::remove_file(&tmp);
                if !path.exists() {
                    return Err(e.into());
                }
            }
        }
        self.conn.execute(
            &format!(
                "INSERT INTO artifacts(hash, size, kind, created_at, last_used_at, pinned)
                 VALUES (?1, ?2, ?3, {NOW}, {NOW}, 0)
                 ON CONFLICT(hash) DO UPDATE SET
                   last_used_at = excluded.last_used_at, kind = excluded.kind"
            ),
            params![hash, bytes.len() as i64, kind],
        )?;
        Ok(hash)
    }

    /// Read a blob and verify its hash (mismatch -> `ARTIFACT_CORRUPT`).
    pub fn get_artifact(&mut self, hash: &str) -> Result<Vec<u8>, StoreError> {
        let path = self.artifact_path(hash)?;
        let bytes = std::fs::read(&path).map_err(|_| StoreError::ArtifactCorrupt(hash.into()))?;
        if blake3::hash(&bytes).to_hex().as_str() != hash {
            return Err(StoreError::ArtifactCorrupt(hash.into()));
        }
        if self.writer {
            self.conn.execute(
                &format!("UPDATE artifacts SET last_used_at = {NOW} WHERE hash = ?1"),
                params![hash],
            )?;
        }
        Ok(bytes)
    }

    pub fn artifact_exists(&self, hash: &str) -> bool {
        self.artifact_path(hash)
            .map(|p| p.exists())
            .unwrap_or(false)
    }

    pub fn pin_artifact(&mut self, hash: &str, pinned: bool) -> Result<(), StoreError> {
        self.ensure_writer()?;
        self.conn.execute(
            "UPDATE artifacts SET pinned = ?2 WHERE hash = ?1",
            params![hash, pinned as i64],
        )?;
        Ok(())
    }

    /// Evict least-recently-used unpinned blobs until the store fits `max_bytes`.
    pub fn gc_artifacts(&mut self, max_bytes: u64) -> Result<GcReport, StoreError> {
        self.ensure_writer()?;
        let budget = max_bytes.min(i64::MAX as u64) as i64;
        let mut total: i64 = self.conn.query_row(
            "SELECT COALESCE(SUM(size), 0) FROM artifacts WHERE pinned = 0",
            [],
            |r| r.get(0),
        )?;
        let mut report = GcReport::default();
        if total <= budget {
            return Ok(report);
        }
        let candidates: Vec<(String, i64)> = {
            let mut stmt = self.conn.prepare(
                "SELECT hash, size FROM artifacts WHERE pinned = 0
                 ORDER BY last_used_at ASC, created_at ASC",
            )?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<Result<_, _>>()?
        };
        for (hash, size) in candidates {
            if total <= budget {
                break;
            }
            if let Ok(path) = self.artifact_path(&hash) {
                let _ = std::fs::remove_file(path);
            }
            self.conn
                .execute("DELETE FROM artifacts WHERE hash = ?1", params![hash])?;
            total -= size;
            report.evicted += 1;
            report.freed_bytes += size as u64;
        }
        Ok(report)
    }

    /// Clear projection tables and replay the event log through the (Phase 1
    /// empty) updaters.
    pub fn rebuild_projections(&mut self) -> Result<(), StoreError> {
        self.ensure_writer()?;
        let tx = self.conn.transaction()?;
        for table in PROJECTION_TABLES {
            tx.execute(&format!("DELETE FROM {table}"), [])?;
        }
        {
            let mut stmt = tx.prepare(
                "SELECT seq, v, run_id, ts, kind, task_id, attempt, candidate, payload
                 FROM events ORDER BY seq",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let payload_json: String = row.get(8)?;
                let payload: EventPayload = serde_json::from_str(&payload_json)?;
                let event = Event {
                    seq: row.get::<_, i64>(0)? as u64,
                    v: row.get::<_, i64>(1)? as u32,
                    run_id: row.get(2)?,
                    ts: row.get(3)?,
                    kind: row.get(4)?,
                    task_id: row.get(5)?,
                    attempt: row.get::<_, Option<i64>>(6)?.map(|a| a as u32),
                    candidate: row.get::<_, Option<i64>>(7)?.map(|c| c as u32),
                    payload,
                };
                projections::apply_event(&event)?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn integrity_check(&self) -> Result<String, StoreError> {
        Ok(self
            .conn
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))?)
    }

    /// `true` if the FTS5 extension is usable in this SQLite build.
    pub fn probe_fts5() -> Result<(), StoreError> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch("CREATE VIRTUAL TABLE probe USING fts5(x);")?;
        Ok(())
    }

    fn ensure_writer(&self) -> Result<(), StoreError> {
        if self.writer {
            Ok(())
        } else {
            Err(StoreError::ReadOnly)
        }
    }

    fn artifact_dir(&self) -> Result<PathBuf, StoreError> {
        self.root
            .as_ref()
            .map(|r| r.join("artifacts"))
            .ok_or(StoreError::NoArtifactRoot)
    }

    fn artifact_path(&self, hash: &str) -> Result<PathBuf, StoreError> {
        if !is_valid_hash(hash) {
            return Err(StoreError::ArtifactCorrupt(hash.into()));
        }
        Ok(self.artifact_dir()?.join(&hash[0..2]).join(&hash[2..]))
    }
}

fn acquire_writer_lock(root: &Path) -> Result<Connection, StoreError> {
    let lock = Connection::open(root.join("nox.db.lock"))?;
    lock.busy_timeout(Duration::ZERO)?;
    lock.execute_batch("PRAGMA locking_mode=EXCLUSIVE;")?;
    match lock.execute_batch("BEGIN EXCLUSIVE;") {
        Ok(()) => Ok(lock),
        Err(e)
            if matches!(
                e.sqlite_error_code(),
                Some(ErrorCode::DatabaseBusy) | Some(ErrorCode::DatabaseLocked)
            ) =>
        {
            Err(StoreError::Locked(root.join("nox.db.lock")))
        }
        Err(e) => Err(e.into()),
    }
}

fn apply_pragmas(conn: &Connection, wal: bool) -> Result<(), StoreError> {
    if wal {
        conn.execute_batch("PRAGMA journal_mode=WAL;")?;
    }
    conn.execute_batch(
        "PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;",
    )?;
    Ok(())
}

fn is_valid_hash(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

fn run_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RunSummary> {
    Ok(RunSummary {
        run_id: row.get(0)?,
        goal: row.get(1)?,
        status: row.get(2)?,
        created_at: row.get(3)?,
        integration_branch: row.get(4)?,
    })
}
