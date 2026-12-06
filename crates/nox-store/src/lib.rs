//! NOX store: SQLite single-writer, event log, snapshots, projections, artifact store.

mod error;
mod migrations;
mod projections;
mod store;

pub use error::StoreError;
pub use migrations::SCHEMA_VERSION;
pub use store::{GcReport, RunSummary, Store};
