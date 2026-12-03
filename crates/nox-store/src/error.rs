//! typed errors with stable `code` strings (NOX spec 1.8).

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("STORE_LOCKED: another writer holds the database lock")]
    StoreLocked,
    #[error("ARTIFACT_CORRUPT: blob hash mismatch for {0}")]
    ArtifactCorrupt(String),
    #[error("ARTIFACT_MISSING: no blob {0}")]
    ArtifactMissing(String),
    #[error("SQLITE: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("IO: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("MIGRATION: {0}")]
    Migration(String),
    #[error("NOT_FOUND: {0}")]
    NotFound(String),
}

impl StoreError {
    /// stable machine code
    pub fn code(&self) -> &'static str {
        match self {
            StoreError::StoreLocked => "STORE_LOCKED",
            StoreError::ArtifactCorrupt(_) => "ARTIFACT_CORRUPT",
            StoreError::ArtifactMissing(_) => "ARTIFACT_MISSING",
            StoreError::Sqlite(_) => "SQLITE",
            StoreError::Io(_) => "IO",
            StoreError::Json(_) => "JSON",
            StoreError::Migration(_) => "MIGRATION",
            StoreError::NotFound(_) => "NOT_FOUND",
        }
    }
}

pub type Result<T> = std::result::Result<T, StoreError>;
