//! NOX testkit: virtual clock, event builders, in-memory store and fault
//! injection helpers.

use nox_protocol::{EventPayload, NewEvent};
use nox_store::{Store, StoreError};
use time::{format_description::well_known::Rfc3339, Duration, OffsetDateTime};

/// Deterministic clock for tests (never reads the host clock).
#[derive(Debug, Clone)]
pub struct VirtualClock {
    now: OffsetDateTime,
}

impl VirtualClock {
    /// Start at a fixed instant (Unix seconds).
    pub fn at_unix(seconds: i64) -> Self {
        Self {
            now: OffsetDateTime::from_unix_timestamp(seconds).expect("valid unix timestamp"),
        }
    }

    /// Default test epoch: 2026-01-01T00:00:00Z.
    pub fn new() -> Self {
        Self::at_unix(1_767_225_600)
    }

    pub fn now(&self) -> OffsetDateTime {
        self.now
    }

    /// RFC3339 timestamp for event envelopes.
    pub fn now_rfc3339(&self) -> String {
        self.now
            .format(&Rfc3339)
            .expect("RFC3339 formatting cannot fail")
    }

    pub fn advance(&mut self, duration: Duration) {
        self.now += duration;
    }

    pub fn advance_ms(&mut self, millis: i64) {
        self.advance(Duration::milliseconds(millis));
    }
}

impl Default for VirtualClock {
    fn default() -> Self {
        Self::new()
    }
}

/// Builder for [`NewEvent`] with the accumulated virtual time as `ts`.
#[derive(Debug, Clone)]
pub struct EventBuilder {
    run_id: i64,
    ts: String,
    payload: EventPayload,
    task_id: Option<String>,
    attempt: Option<u32>,
    candidate: Option<u32>,
}

impl EventBuilder {
    pub fn new(run_id: i64, clock: &VirtualClock, payload: EventPayload) -> Self {
        Self {
            run_id,
            ts: clock.now_rfc3339(),
            payload,
            task_id: None,
            attempt: None,
            candidate: None,
        }
    }

    pub fn task(mut self, task_id: impl Into<String>) -> Self {
        self.task_id = Some(task_id.into());
        self
    }

    pub fn attempt(mut self, attempt: u32) -> Self {
        self.attempt = Some(attempt);
        self
    }

    pub fn candidate(mut self, candidate: u32) -> Self {
        self.candidate = Some(candidate);
        self
    }

    pub fn build(self) -> NewEvent {
        let mut event = NewEvent::new(self.run_id, self.ts, self.payload);
        event.task_id = self.task_id;
        event.attempt = self.attempt;
        event.candidate = self.candidate;
        event
    }
}

/// In-memory store constructor for tests.
pub fn test_store() -> Result<Store, StoreError> {
    Store::open_memory()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_formats_rfc3339_and_advances() {
        let mut clock = VirtualClock::at_unix(0);
        assert_eq!(clock.now_rfc3339(), "1970-01-01T00:00:00Z");
        clock.advance_ms(1500);
        assert_eq!(clock.now_rfc3339(), "1970-01-01T00:00:01.5Z");
    }

    #[test]
    fn builder_sets_envelope_fields() {
        let mut clock = VirtualClock::new();
        let event = EventBuilder::new(
            3,
            &clock,
            EventPayload::AttemptStarted {
                model_id: "m".into(),
                level: 2,
                prompt_hash: "abc".into(),
            },
        )
        .task("T4")
        .attempt(2)
        .candidate(1)
        .build();
        assert_eq!(event.run_id, 3);
        assert_eq!(event.task_id.as_deref(), Some("T4"));
        assert_eq!(event.attempt, Some(2));
        assert_eq!(event.kind(), "AttemptStarted");
        clock.advance_ms(10);
        assert_ne!(event.ts, clock.now_rfc3339());
    }

    #[test]
    fn in_memory_store_works() {
        let mut store = test_store().unwrap();
        let clock = VirtualClock::new();
        let event = EventBuilder::new(
            1,
            &clock,
            EventPayload::RunCreated {
                goal: "g".into(),
                config_hash: "h".into(),
            },
        )
        .build();
        store.append(vec![event]).unwrap();
        assert_eq!(store.event_count(1).unwrap(), 1);
    }
}
