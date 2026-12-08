//! Projections (derived from events; droppable + rebuilt by `nox rebuild-projections`). (NOX spec 2.7.)
//! Updaters write the rows the runtime derives from events it has just appended.

use crate::error::Result;
use crate::events::Store;
use nox_protocol::Plan;
use rusqlite::params;

/// Projection tables rebuilt by replaying `events`.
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

/// Drop projection rows; the runtime re-derives them from the authoritative event log.
pub fn rebuild_projections(store: &mut Store) -> Result<()> {
    let conn = store.conn_mut();
    let tx = conn.transaction()?;
    for t in PROJECTION_TABLES {
        tx.execute(&format!("DELETE FROM {t}"), [])?;
    }
    tx.commit()?;
    Ok(())
}

/// One `runs` row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunRow {
    pub run_id: i64,
    pub goal: String,
    pub status: String,
    pub created_at: String,
    pub design_artifact: Option<String>,
    pub plan_artifact: Option<String>,
    pub integration_branch: Option<String>,
    pub config_hash: String,
}

/// One `tasks` row as read back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskRow {
    pub task_id: String,
    pub title: String,
    pub kind: String,
    pub status: String,
    pub card_artifact: String,
    pub group_id: String,
}

impl Store {
    /// Insert or replace the `runs` row.
    pub fn upsert_run(&mut self, r: &RunRow) -> Result<()> {
        self.conn_mut().execute(
            "INSERT INTO runs(run_id, goal, status, created_at, design_artifact, plan_artifact, integration_branch, config_hash)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(run_id) DO UPDATE SET goal=excluded.goal, status=excluded.status,
               design_artifact=excluded.design_artifact, plan_artifact=excluded.plan_artifact,
               integration_branch=excluded.integration_branch, config_hash=excluded.config_hash",
            params![
                r.run_id,
                r.goal,
                r.status,
                r.created_at,
                r.design_artifact,
                r.plan_artifact,
                r.integration_branch,
                r.config_hash
            ],
        )?;
        Ok(())
    }

    /// Replace the run's `tasks` and `task_edges` rows from an accepted plan.
    /// `card_artifacts[i]` is the artifact hash of `plan.tasks[i]`; `updated_seq` the `PlanAccepted` seq.
    pub fn record_plan(
        &mut self,
        run_id: i64,
        plan: &Plan,
        card_artifacts: &[String],
        updated_seq: u64,
    ) -> Result<()> {
        let tx = self.conn_mut().transaction()?;
        tx.execute("DELETE FROM tasks WHERE run_id=?1", params![run_id])?;
        tx.execute("DELETE FROM task_edges WHERE run_id=?1", params![run_id])?;
        for (i, t) in plan.tasks.iter().enumerate() {
            let group = plan
                .groups
                .iter()
                .find(|g| g.task_ids.contains(&t.id))
                .map(|g| g.id.clone())
                .unwrap_or_default();
            let kind = serde_json::to_value(t.kind)?
                .as_str()
                .unwrap_or_default()
                .to_string();
            let status = if t.depends_on.is_empty() {
                "ready"
            } else {
                "pending"
            };
            tx.execute(
                "INSERT INTO tasks(run_id, task_id, title, kind, status, card_artifact, group_id, updated_seq)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    run_id,
                    t.id,
                    t.title,
                    kind,
                    status,
                    card_artifacts.get(i),
                    group,
                    updated_seq as i64
                ],
            )?;
            for d in &t.depends_on {
                tx.execute(
                    "INSERT OR IGNORE INTO task_edges(run_id, task_id, other_id, kind) VALUES (?1, ?2, ?3, 'depends_on')",
                    params![run_id, t.id, d],
                )?;
            }
            for c in &t.conflicts_with {
                tx.execute(
                    "INSERT OR IGNORE INTO task_edges(run_id, task_id, other_id, kind) VALUES (?1, ?2, ?3, 'conflicts_with')",
                    params![run_id, t.id, c],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// `tasks` rows for a run, ordered by task id.
    pub fn tasks(&self, run_id: i64) -> Result<Vec<TaskRow>> {
        let mut stmt = self.conn().prepare(
            "SELECT task_id, title, kind, status, card_artifact, group_id FROM tasks WHERE run_id=?1 ORDER BY task_id",
        )?;
        let rows = stmt.query_map(params![run_id], |r| {
            Ok(TaskRow {
                task_id: r.get(0)?,
                title: r.get(1)?,
                kind: r.get(2)?,
                status: r.get(3)?,
                card_artifact: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                group_id: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// `task_edges` rows `(task_id, other_id, kind)` for a run.
    pub fn task_edges(&self, run_id: i64) -> Result<Vec<(String, String, String)>> {
        let mut stmt = self.conn().prepare(
            "SELECT task_id, other_id, kind FROM task_edges WHERE run_id=?1 ORDER BY task_id, other_id, kind",
        )?;
        let rows = stmt.query_map(params![run_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn rebuild_clears_projections() {
        let mut s = crate::Store::open_in_memory().unwrap();
        super::rebuild_projections(&mut s).unwrap();
    }
}
