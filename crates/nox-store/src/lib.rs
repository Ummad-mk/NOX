//! nox-store: SQLite single-writer, event log, snapshots, artifact store, projections. See NOX spec 2.7 + Phase 1.

mod artifacts;
pub mod config;
mod error;
mod events;
mod migrate;
mod projections;
mod snapshots;
mod timeutil;

pub use artifacts::{atomic_write, ArtifactInfo, ArtifactStore};
pub use config::{Config, ConfigError, IdeSource, SUBAGENT_PROVIDERS};
pub use error::{Result, StoreError};
pub use events::{EventQuery, Store};
pub use migrate::{migration_files, SCHEMA_VERSION};
pub use projections::{rebuild_projections, AttemptRow, MergeRow, RunRow, TaskRow, TaskStatusRow};
pub use snapshots::{latest_snapshot, save_snapshot, Snapshot, SnapshotExt};
pub use timeutil::now_rfc3339_ms;

/// FTS5 availability probe (rusqlite bundled; F2 VERIFIED).
pub fn fts5_available() -> bool {
    rusqlite::Connection::open_in_memory()
        .map(|c| {
            c.execute_batch("CREATE VIRTUAL TABLE t USING fts5(a);")
                .is_ok()
        })
        .unwrap_or(false)
}

pub use nox_protocol::{Event, EventPayload, NewEvent};
