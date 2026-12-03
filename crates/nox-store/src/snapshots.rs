//! Snapshots; retention keep last 5. (NOX spec 2.7.)

use crate::error::Result;
use crate::events::Store;
use rusqlite::params;

const RETENTION: u32 = 5;

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub run_id: i64,
    pub seq: u64,
    pub state_json: String,
    pub created_at: String,
}

pub fn save_snapshot(store: &mut Store, run_id: i64, seq: u64, state_json: &str) -> Result<()> {
    store.conn_mut().execute(
        "INSERT INTO snapshots(run_id, seq, state_json, created_at) VALUES (?1,?2,?3,?4)
         ON CONFLICT(run_id, seq) DO UPDATE SET state_json=excluded.state_json, created_at=excluded.created_at",
        params![run_id, seq as i64, state_json, crate::timeutil::now_rfc3339_ms()],
    )?;
    // retention: keep last RETENTION
    store.conn_mut().execute(
        "DELETE FROM snapshots WHERE run_id=?1 AND seq NOT IN (
             SELECT seq FROM snapshots WHERE run_id=?1 ORDER BY seq DESC LIMIT ?2)",
        params![run_id, RETENTION as i64],
    )?;
    Ok(())
}

pub fn latest_snapshot(store: &Store, run_id: i64) -> Result<Option<Snapshot>> {
    let row = store.conn().query_row(
        "SELECT run_id, seq, state_json, created_at FROM snapshots WHERE run_id=?1 ORDER BY seq DESC LIMIT 1",
        params![run_id],
        |r| Ok(Snapshot { run_id: r.get(0)?, seq: r.get::<_, i64>(1)? as u64, state_json: r.get(2)?, created_at: r.get(3)? }),
    ).ok();
    Ok(row)
}

// Free-function form matching nox-store API + method form.
pub trait SnapshotExt {
    fn save_snapshot(&mut self, run_id: i64, seq: u64, state_json: &str) -> Result<()>;
    fn latest_snapshot(&self, run_id: i64) -> Result<Option<Snapshot>>;
}
impl SnapshotExt for Store {
    fn save_snapshot(&mut self, run_id: i64, seq: u64, state_json: &str) -> Result<()> {
        save_snapshot(self, run_id, seq, state_json)
    }
    fn latest_snapshot(&self, run_id: i64) -> Result<Option<Snapshot>> {
        latest_snapshot(self, run_id)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn keeps_last_5() {
        let mut s = crate::Store::open_in_memory().unwrap();
        for i in 0..10u64 {
            super::save_snapshot(&mut s, 1, i, "{}").unwrap();
        }
        assert!(super::latest_snapshot(&s, 1).unwrap().unwrap().seq == 9);
        let n: i64 = s
            .conn()
            .query_row("SELECT COUNT(*) FROM snapshots WHERE run_id=1", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(n, 5);
    }
}
