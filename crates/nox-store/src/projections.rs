//! Projection tables (derived from events). Phase 1 ships the rebuild skeleton
//! with empty updaters; the Phase 2 reducer fills them in.

use nox_protocol::Event;

use crate::error::StoreError;

/// Tables that `rebuild_projections` clears before replaying the event log.
pub(crate) const PROJECTION_TABLES: &[&str] = &[
    "runs",
    "tasks",
    "task_edges",
    "attempts",
    "checks",
    "merge_queue",
    "merges",
    "models",
    "router_stats",
    "lessons",
    "resource_samples",
];

/// Apply one event to the projections. Phase 1: intentionally empty.
pub(crate) fn apply_event(_event: &Event) -> Result<(), StoreError> {
    Ok(())
}
