//! nox-testkit: VirtualClock, in-memory store, event builders. (NOX spec Phase 1.)

pub mod mock_adapter;

pub use nox_core;
pub use nox_store::Store;

/// Deterministic virtual clock; nox-core is clock-free, tests inject `now`.
/// `now_ms` = milliseconds since the Unix epoch (synthetic). `timestamp()` renders RFC3339 UTC ms.
#[derive(Clone, Debug)]
pub struct VirtualClock {
    now_ms: i64,
}

impl VirtualClock {
    pub fn at_ms(now_ms: i64) -> Self {
        Self { now_ms }
    }
    pub fn now_ms(&self) -> i64 {
        self.now_ms
    }
    pub fn advance_ms(&mut self, delta_ms: i64) {
        self.now_ms += delta_ms;
    }
    pub fn timestamp(&self) -> nox_protocol::Timestamp {
        let dt = time::OffsetDateTime::from_unix_timestamp_nanos(self.now_ms as i128 * 1_000_000)
            .unwrap_or(time::OffsetDateTime::UNIX_EPOCH);
        let s = dt
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_else(|_| "1970-01-01T00:00:00.000Z".into());
        // millisecond precision
        match s.split_once('.') {
            Some((h, f)) => {
                let mut f = f.trim_end_matches('Z').to_string();
                f.truncate(3);
                while f.len() < 3 {
                    f.push('0');
                }
                format!("{h}.{f}Z")
            }
            None => format!("{}.000Z", s.trim_end_matches('Z')),
        }
    }
}

/// In-memory store constructor (single writer by construction).
pub fn in_memory_store() -> nox_store::Result<Store> {
    Store::open_in_memory()
}

/// Event builder helpers.
pub fn event(run_id: i64, ts: &str, payload: nox_protocol::EventPayload) -> nox_protocol::NewEvent {
    nox_protocol::NewEvent {
        run_id,
        ts: ts.to_string(),
        task_id: None,
        attempt: None,
        candidate: None,
        payload,
    }
}

pub fn task_event(
    run_id: i64,
    ts: &str,
    task_id: &str,
    payload: nox_protocol::EventPayload,
) -> nox_protocol::NewEvent {
    nox_protocol::NewEvent {
        run_id,
        ts: ts.to_string(),
        task_id: Some(task_id.to_string()),
        attempt: None,
        candidate: None,
        payload,
    }
}

pub fn attempt_event(
    run_id: i64,
    ts: &str,
    task_id: &str,
    attempt: u32,
    candidate: u32,
    payload: nox_protocol::EventPayload,
) -> nox_protocol::NewEvent {
    nox_protocol::NewEvent {
        run_id,
        ts: ts.to_string(),
        task_id: Some(task_id.to_string()),
        attempt: Some(attempt),
        candidate: Some(candidate),
        payload,
    }
}

pub use nox_store::now_rfc3339_ms;

#[cfg(test)]
mod tests {
    #[test]
    fn virtual_clock_monotonic_and_timestamp() {
        let mut c = super::VirtualClock::at_ms(1_000);
        c.advance_ms(5);
        assert_eq!(c.now_ms(), 1005);
        let ts = c.timestamp();
        assert!(ts.ends_with('Z') && ts.contains('.'), "{ts}");
    }
    #[test]
    fn in_memory_store() {
        let _s = super::in_memory_store().unwrap();
    }
}
