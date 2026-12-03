//! Projections (derived from events; droppable + rebuilt by `nox rebuild-projections`).
//! Phase 1: empty updaters + rebuild skeleton. (NOX spec 2.7.)

use crate::error::Result;
use crate::events::Store;

/// Projection tables rebuilt by replaying `events`. Phase 1 no-op updaters; reducer is Phase 2.
pub const PROJECTION_TABLES: &[&str] = &[
    "runs",
    "tasks",
    "task_edges",
    "attempts",
    "checks",
    "merge_queue",
    "merges",
    "router_stats",
];

/// Drop and rebuild projection tables from the authoritative event log.
/// Phase 1 skeleton: clears projections; full reducer replay lands in Phase 2 (`nox rebuild-projections`).
pub fn rebuild_projections(store: &mut Store) -> Result<()> {
    let conn = store.conn_mut();
    let tx = conn.transaction()?;
    for t in PROJECTION_TABLES {
        tx.execute(&format!("DELETE FROM {t}"), [])?;
    }
    // Phase 2: replay events: replay events through nox-core::step to rebuild. Skeleton only.
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn rebuild_clears_projections() {
        let mut s = crate::Store::open_in_memory().unwrap();
        super::rebuild_projections(&mut s).unwrap();
    }
}
