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

/// Execution columns of a `tasks` row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaskStatusRow {
    pub task_id: String,
    pub kind: String,
    pub status: String,
    pub group_id: String,
    pub level: u8,
    pub model_id: Option<String>,
    pub rung: u8,
    pub attempts_counted: u32,
    pub updated_seq: u64,
}

/// One `attempts` row; `None` columns are left unchanged by [`Store::upsert_attempt`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AttemptRow {
    pub task_id: String,
    pub attempt: u32,
    pub model_id: Option<String>,
    pub level: Option<u8>,
    pub status: Option<String>,
    pub failure_class: Option<String>,
    pub error_sig: Option<String>,
    pub base_commit: Option<String>,
    pub branch: Option<String>,
    pub prompt_artifact: Option<String>,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
}

/// One `merges` row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeRow {
    pub idx: i64,
    pub task_id: String,
    pub old_head: String,
    pub new_head: String,
    pub branch: String,
    pub checkpoint: bool,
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
                // seeded runs have execution rows with no planning columns yet
                title: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                kind: r.get(2)?,
                status: r.get(3)?,
                card_artifact: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                group_id: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// A split (ladder R4): rows for the children, the parent `superseded`, and whatever depended
    /// on or conflicted with the parent now pointing at the children.
    /// `card_artifacts[i]` is the artifact hash of `children[i]`.
    pub fn record_split(
        &mut self,
        run_id: i64,
        parent: &str,
        children: &[nox_protocol::TaskCard],
        card_artifacts: &[String],
        updated_seq: u64,
    ) -> Result<()> {
        let tx = self.conn_mut().transaction()?;
        let group: Option<String> = tx
            .query_row(
                "SELECT group_id FROM tasks WHERE run_id=?1 AND task_id=?2",
                params![run_id, parent],
                |r| r.get(0),
            )
            .ok();
        for (i, c) in children.iter().enumerate() {
            let kind = serde_json::to_value(c.kind)?
                .as_str()
                .unwrap_or_default()
                .to_string();
            let status = if c.depends_on.is_empty() {
                "ready"
            } else {
                "pending"
            };
            tx.execute(
                "INSERT OR REPLACE INTO tasks(run_id, task_id, title, kind, status, card_artifact, group_id, updated_seq)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    run_id,
                    c.id,
                    c.title,
                    kind,
                    status,
                    card_artifacts.get(i),
                    group,
                    updated_seq as i64
                ],
            )?;
            for d in &c.depends_on {
                tx.execute(
                    "INSERT OR IGNORE INTO task_edges(run_id, task_id, other_id, kind) VALUES (?1, ?2, ?3, 'depends_on')",
                    params![run_id, c.id, d],
                )?;
            }
            for o in &c.conflicts_with {
                tx.execute(
                    "INSERT OR IGNORE INTO task_edges(run_id, task_id, other_id, kind) VALUES (?1, ?2, ?3, 'conflicts_with')",
                    params![run_id, c.id, o],
                )?;
            }
        }
        for kind in ["depends_on", "conflicts_with"] {
            let from: Vec<String> = {
                let mut stmt = tx.prepare(
                    "SELECT task_id FROM task_edges WHERE run_id=?1 AND other_id=?2 AND kind=?3",
                )?;
                let rows = stmt.query_map(params![run_id, parent, kind], |r| r.get(0))?;
                rows.collect::<rusqlite::Result<Vec<String>>>()?
            };
            tx.execute(
                "DELETE FROM task_edges WHERE run_id=?1 AND other_id=?2 AND kind=?3",
                params![run_id, parent, kind],
            )?;
            for t in from {
                for c in children {
                    tx.execute(
                        "INSERT OR IGNORE INTO task_edges(run_id, task_id, other_id, kind) VALUES (?1, ?2, ?3, ?4)",
                        params![run_id, t, c.id, kind],
                    )?;
                }
            }
        }
        tx.execute(
            "UPDATE tasks SET status='superseded', updated_seq=?3 WHERE run_id=?1 AND task_id=?2",
            params![run_id, parent, updated_seq as i64],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// A replan (ladder R6): rows for the new tasks, the replaced tasks `superseded`, and the
    /// edges of the replaced tasks dropped. `card_artifacts[i]` is the hash of `tasks[i]`;
    /// `group_of` gives a new task's group id.
    pub fn record_replan(
        &mut self,
        run_id: i64,
        superseded: &[String],
        tasks: &[nox_protocol::TaskCard],
        card_artifacts: &[String],
        group_of: &dyn Fn(&str) -> Option<String>,
        updated_seq: u64,
    ) -> Result<()> {
        let tx = self.conn_mut().transaction()?;
        for id in superseded {
            tx.execute(
                "UPDATE tasks SET status='superseded', updated_seq=?3 WHERE run_id=?1 AND task_id=?2",
                params![run_id, id, updated_seq as i64],
            )?;
            tx.execute(
                "DELETE FROM task_edges WHERE run_id=?1 AND (task_id=?2 OR other_id=?2)",
                params![run_id, id],
            )?;
        }
        for (i, c) in tasks.iter().enumerate() {
            let kind = serde_json::to_value(c.kind)?
                .as_str()
                .unwrap_or_default()
                .to_string();
            tx.execute(
                "INSERT OR REPLACE INTO tasks(run_id, task_id, title, kind, status, card_artifact, group_id, updated_seq)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    run_id,
                    c.id,
                    c.title,
                    kind,
                    if c.depends_on.is_empty() { "ready" } else { "pending" },
                    card_artifacts.get(i),
                    group_of(&c.id),
                    updated_seq as i64
                ],
            )?;
            for d in &c.depends_on {
                tx.execute(
                    "INSERT OR IGNORE INTO task_edges(run_id, task_id, other_id, kind) VALUES (?1, ?2, ?3, 'depends_on')",
                    params![run_id, c.id, d],
                )?;
            }
            for o in &c.conflicts_with {
                tx.execute(
                    "INSERT OR IGNORE INTO task_edges(run_id, task_id, other_id, kind) VALUES (?1, ?2, ?3, 'conflicts_with')",
                    params![run_id, c.id, o],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Upsert a task's execution columns (seeded runs have no planning row yet).
    pub fn upsert_task_status(&mut self, run_id: i64, t: &TaskStatusRow) -> Result<()> {
        self.conn_mut().execute(
            "INSERT INTO tasks(run_id, task_id, kind, status, group_id, level, model_id, rung, attempts_counted, updated_seq)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(run_id, task_id) DO UPDATE SET status=excluded.status, level=excluded.level,
               model_id=excluded.model_id, rung=excluded.rung, attempts_counted=excluded.attempts_counted,
               updated_seq=excluded.updated_seq",
            params![
                run_id,
                t.task_id,
                t.kind,
                t.status,
                t.group_id,
                t.level,
                t.model_id,
                t.rung,
                t.attempts_counted,
                t.updated_seq as i64
            ],
        )?;
        Ok(())
    }

    /// Insert or update one `attempts` row (columns left `None` keep their value).
    pub fn upsert_attempt(&mut self, run_id: i64, a: &AttemptRow) -> Result<()> {
        self.conn_mut().execute(
            "INSERT INTO attempts(run_id, task_id, attempt, candidate, model_id, level, status, failure_class,
               error_sig, base_commit, branch, prompt_artifact, started_at, finished_at)
             VALUES (?1, ?2, ?3, 1, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
             ON CONFLICT(run_id, task_id, attempt, candidate) DO UPDATE SET
               model_id=COALESCE(excluded.model_id, model_id), level=COALESCE(excluded.level, level),
               status=COALESCE(excluded.status, status), failure_class=COALESCE(excluded.failure_class, failure_class),
               error_sig=COALESCE(excluded.error_sig, error_sig), base_commit=COALESCE(excluded.base_commit, base_commit),
               branch=COALESCE(excluded.branch, branch), prompt_artifact=COALESCE(excluded.prompt_artifact, prompt_artifact),
               started_at=COALESCE(excluded.started_at, started_at), finished_at=COALESCE(excluded.finished_at, finished_at)",
            params![
                run_id,
                a.task_id,
                a.attempt,
                a.model_id,
                a.level,
                a.status,
                a.failure_class,
                a.error_sig,
                a.base_commit,
                a.branch,
                a.prompt_artifact,
                a.started_at,
                a.finished_at
            ],
        )?;
        Ok(())
    }

    /// `attempts` rows of one task, oldest first.
    pub fn attempts(&self, run_id: i64, task_id: &str) -> Result<Vec<AttemptRow>> {
        let mut stmt = self.conn().prepare(
            "SELECT task_id, attempt, model_id, level, status, failure_class, error_sig, base_commit, branch,
               prompt_artifact, started_at, finished_at
             FROM attempts WHERE run_id=?1 AND task_id=?2 ORDER BY attempt",
        )?;
        let rows = stmt.query_map(params![run_id, task_id], |r| {
            Ok(AttemptRow {
                task_id: r.get(0)?,
                attempt: r.get(1)?,
                model_id: r.get(2)?,
                level: r.get(3)?,
                status: r.get(4)?,
                failure_class: r.get(5)?,
                error_sig: r.get(6)?,
                base_commit: r.get(7)?,
                branch: r.get(8)?,
                prompt_artifact: r.get(9)?,
                started_at: r.get(10)?,
                finished_at: r.get(11)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Record one check result.
    #[allow(clippy::too_many_arguments)]
    pub fn record_check(
        &mut self,
        run_id: i64,
        task_id: &str,
        attempt: u32,
        check_id: &str,
        phase: &str,
        status: &str,
        duration_ms: u64,
        output_artifact: Option<&str>,
    ) -> Result<()> {
        self.conn_mut().execute(
            "INSERT OR REPLACE INTO checks(run_id, task_id, attempt, candidate, check_id, phase, status, duration_ms, output_artifact)
             VALUES (?1, ?2, ?3, 1, ?4, ?5, ?6, ?7, ?8)",
            params![run_id, task_id, attempt, check_id, phase, status, duration_ms as i64, output_artifact],
        )?;
        Ok(())
    }

    /// Mirror one merge-queue item (`status` queued|rebasing|checking) or remove it (`None`).
    pub fn set_merge_queue(
        &mut self,
        run_id: i64,
        task_id: &str,
        item: Option<(u32, &str, &str, &str, u64)>,
    ) -> Result<()> {
        match item {
            None => {
                self.conn_mut().execute(
                    "DELETE FROM merge_queue WHERE run_id=?1 AND task_id=?2",
                    params![run_id, task_id],
                )?;
            }
            Some((attempt, branch, base, status, seq)) => {
                self.conn_mut().execute(
                    "INSERT OR REPLACE INTO merge_queue(run_id, task_id, attempt, candidate, branch, base_commit, status, enqueued_seq)
                     VALUES (?1, ?2, ?3, 1, ?4, ?5, ?6, ?7)",
                    params![run_id, task_id, attempt, branch, base, status, seq as i64],
                )?;
            }
        }
        Ok(())
    }

    /// Append one integration-head movement; returns its 1-based index.
    pub fn record_merge(
        &mut self,
        run_id: i64,
        task_id: &str,
        old_head: &str,
        new_head: &str,
        branch: &str,
    ) -> Result<i64> {
        let idx: i64 = self.conn().query_row(
            "SELECT COALESCE(MAX(idx), 0) + 1 FROM merges WHERE run_id=?1",
            params![run_id],
            |r| r.get(0),
        )?;
        self.conn_mut().execute(
            "INSERT INTO merges(run_id, idx, task_id, old_head, new_head, branch) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![run_id, idx, task_id, old_head, new_head, branch],
        )?;
        Ok(idx)
    }

    /// Mark merges covered by a green checkpoint.
    pub fn mark_checkpoint(&mut self, run_id: i64, task_ids: &[String]) -> Result<()> {
        for t in task_ids {
            self.conn_mut().execute(
                "UPDATE merges SET checkpoint=1 WHERE run_id=?1 AND task_id=?2",
                params![run_id, t],
            )?;
        }
        Ok(())
    }

    /// Forget merges after an integration reset to `to_commit` (rows from the one whose
    /// `old_head == to_commit` onwards).
    pub fn drop_merges_from(&mut self, run_id: i64, to_commit: &str) -> Result<()> {
        let idx: Option<i64> = self
            .conn()
            .query_row(
                "SELECT MIN(idx) FROM merges WHERE run_id=?1 AND old_head=?2",
                params![run_id, to_commit],
                |r| r.get(0),
            )
            .ok()
            .flatten();
        if let Some(i) = idx {
            self.conn_mut().execute(
                "DELETE FROM merges WHERE run_id=?1 AND idx>=?2",
                params![run_id, i],
            )?;
        }
        Ok(())
    }

    /// `merges` rows of a run in order.
    pub fn merges(&self, run_id: i64) -> Result<Vec<MergeRow>> {
        let mut stmt = self.conn().prepare(
            "SELECT idx, task_id, old_head, new_head, branch, checkpoint FROM merges WHERE run_id=?1 ORDER BY idx",
        )?;
        let rows = stmt.query_map(params![run_id], |r| {
            Ok(MergeRow {
                idx: r.get(0)?,
                task_id: r.get(1)?,
                old_head: r.get(2)?,
                new_head: r.get(3)?,
                branch: r.get(4)?,
                checkpoint: r.get::<_, i64>(5)? != 0,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// `task_edges` row added at run time (e.g. a hard conflict edge).
    pub fn add_task_edge(
        &mut self,
        run_id: i64,
        task_id: &str,
        other_id: &str,
        kind: &str,
    ) -> Result<()> {
        self.conn_mut().execute(
            "INSERT OR IGNORE INTO task_edges(run_id, task_id, other_id, kind) VALUES (?1, ?2, ?3, ?4)",
            params![run_id, task_id, other_id, kind],
        )?;
        Ok(())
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
