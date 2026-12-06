//! Store errors.

use std::path::PathBuf;

/// Errors returned by [`crate::Store`].
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// Another writer already holds the store lock.
    #[error("STORE_LOCKED: another writer holds {0}")]
    Locked(PathBuf),
    /// The database does not exist yet (call `nox init`).
    #[error("database not found: {0}")]
    NotFound(PathBuf),
    /// A blob's contents do not match its content hash.
    #[error("ARTIFACT_CORRUPT: {0}")]
    ArtifactCorrupt(String),
    /// The store was opened read-only and a write was attempted.
    #[error("store is read-only")]
    ReadOnly,
    /// The store has no artifact root (should not happen for on-disk stores).
    #[error("store has no artifact root")]
    NoArtifactRoot,
    /// The database schema is newer than this binary understands.
    #[error("schema_version {found} is newer than supported {supported}")]
    SchemaTooNew { found: i64, supported: i64 },
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

impl StoreError {
    pub fn is_locked(&self) -> bool {
        matches!(self, StoreError::Locked(_))
    }

    pub fn is_artifact_corrupt(&self) -> bool {
        matches!(self, StoreError::ArtifactCorrupt(_))
    }
}
