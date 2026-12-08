//! Cloud capacity per endpoint (NOX spec 2.14 rate limiting, 8.3 `rate_token`, 8.9 endpoint
//! failure), pure: request/token buckets, backoff, circuit breaker. Time comes from event
//! timestamps (state) and the tick's `now`, never from a clock, so replays are identical.

use crate::state::State;

const MINUTE_MS: i64 = 60_000;
const DAY_MS: i64 = 86_400_000;

/// Why an endpoint takes no grant right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    /// `BackoffScheduled` not yet elapsed
    Backoff,
    /// circuit open (`ModelCircuitOpened` less than `circuit_open_s` ago)
    CircuitOpen,
    /// circuit half-open: one probe attempt is already out
    Probing,
    /// `rpm_limit` grants in the last minute
    Rpm,
    /// `tpm_limit` tokens used in the last minute
    Tpm,
    /// `daily_request_cap` grants on this UTC date
    Daily,
}

impl Hold {
    /// Holds that last long enough to route the task elsewhere at once.
    pub fn reroute_now(self) -> bool {
        matches!(self, Hold::CircuitOpen | Hold::Daily)
    }

    pub fn name(self) -> &'static str {
        match self {
            Hold::Backoff => "backoff",
            Hold::CircuitOpen => "circuit open",
            Hold::Probing => "circuit half-open (probe running)",
            Hold::Rpm => "rpm limit",
            Hold::Tpm => "tpm limit",
            Hold::Daily => "daily request cap",
        }
    }
}

/// RFC 3339 UTC timestamp (`2026-12-08T10:11:12.345Z`, as the store writes them) → Unix ms.
pub fn ts_ms(ts: &str) -> Option<i64> {
    let b = ts.as_bytes();
    let num = |r: std::ops::Range<usize>| -> Option<i64> {
        std::str::from_utf8(b.get(r)?).ok()?.parse().ok()
    };
    let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, mi, s) = (num(11..13)?, num(14..16)?, num(17..19)?);
    let ms = if b.get(19) == Some(&b'.') {
        let digits: String = ts[20..]
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        format!("{digits:0<3}")[..3].parse().ok()?
    } else {
        0
    };
    // days from civil (Howard Hinnant)
    let y = if mo <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 24 + h) * 60 + mi) * 60_000 + s * 1000 + ms)
}

/// Whether `endpoint` can take one more grant at `now_ms`, `extra` grants already given this tick.
pub fn hold(state: &State, endpoint: &str, now_ms: i64, extra: u32) -> Option<Hold> {
    let h = state.endpoints.get(endpoint);
    let cfg = state.config.endpoints.get(endpoint);
    if let Some(h) = h {
        if let Some(until) = h.open_until_ms {
            if now_ms < until {
                return Some(Hold::CircuitOpen);
            }
            if crate::ledger::active_grants(state, endpoint) + extra as usize > 0 {
                return Some(Hold::Probing);
            }
        }
        if now_ms < h.backoff_until_ms {
            return Some(Hold::Backoff);
        }
    }
    let cfg = cfg?;
    let empty = crate::state::EndpointHealth::default();
    // no health yet ⇒ empty windows (the first grants of a tick still count via `extra`)
    let h = h.unwrap_or(&empty);
    let extra = extra as u64;
    if cfg.daily_request_cap > 0 {
        let today = now_ms.div_euclid(DAY_MS);
        let n = h
            .grants
            .iter()
            .filter(|t| t.div_euclid(DAY_MS) == today)
            .count() as u64;
        if n + extra >= cfg.daily_request_cap {
            return Some(Hold::Daily);
        }
    }
    if cfg.rpm_limit > 0 {
        let n = h.grants.iter().filter(|t| now_ms - **t < MINUTE_MS).count() as u64;
        if n + extra >= cfg.rpm_limit {
            return Some(Hold::Rpm);
        }
    }
    if cfg.tpm_limit > 0 {
        let used: u64 = h
            .tokens
            .iter()
            .filter(|(t, _)| now_ms - t < MINUTE_MS)
            .map(|(_, n)| n)
            .sum();
        if used >= cfg.tpm_limit {
            return Some(Hold::Tpm);
        }
    }
    None
}

/// Forget grants older than a day and token records older than a minute (relative to `now_ms`).
pub fn prune(h: &mut crate::state::EndpointHealth, now_ms: i64) {
    h.grants.retain(|t| now_ms - t < DAY_MS);
    h.tokens.retain(|(t, _)| now_ms - t < MINUTE_MS);
}

/// Adapter failures that say something about the endpoint (not the task).
pub fn endpoint_failure(signature: &str) -> bool {
    signature.starts_with("INFRA:rpc") || signature == "INFRA:adapter_crashed"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{EndpointCfg, EndpointHealth, State};

    #[test]
    fn parses_store_timestamps() {
        assert_eq!(ts_ms("1970-01-01T00:00:00.000Z"), Some(0));
        assert_eq!(ts_ms("1970-01-02T00:00:01.5Z"), Some(DAY_MS + 1500));
        assert_eq!(ts_ms("2000-03-01T00:00:00Z"), Some(951_868_800_000));
        assert_eq!(ts_ms("2026-12-08T10:11:12.345Z"), Some(1_796_724_672_345));
        assert_eq!(ts_ms("garbage"), None);
    }

    fn state_with(rpm: u64, grants: &[i64]) -> State {
        let mut s = State::new(1);
        s.config.endpoints.insert(
            "m".into(),
            EndpointCfg {
                rpm_limit: rpm,
                ..Default::default()
            },
        );
        s.endpoints.insert(
            "m".into(),
            EndpointHealth {
                grants: grants.to_vec(),
                ..Default::default()
            },
        );
        s
    }

    #[test]
    fn rpm_bucket_counts_grants_in_the_last_minute() {
        let now = 1_000_000;
        let s = state_with(2, &[now - 10_000, now - 20_000]);
        assert_eq!(hold(&s, "m", now, 0), Some(Hold::Rpm));
        assert_eq!(hold(&s, "m", now, 0).map(|h| h.reroute_now()), Some(false));
        // a grant older than a minute no longer counts
        let s = state_with(2, &[now - 10_000, now - 70_000]);
        assert_eq!(hold(&s, "m", now, 0), None);
        // grants this tick fill the rest of the bucket
        assert_eq!(hold(&s, "m", now, 1), Some(Hold::Rpm));
    }

    #[test]
    fn extra_grants_this_tick_fill_an_empty_bucket() {
        let mut s = State::new(1);
        s.config.endpoints.insert(
            "m".into(),
            EndpointCfg {
                rpm_limit: 1,
                ..Default::default()
            },
        );
        assert_eq!(hold(&s, "m", 1_000, 0), None);
        assert_eq!(hold(&s, "m", 1_000, 1), Some(Hold::Rpm));
    }

    #[test]
    fn open_circuit_holds_and_reroutes_now() {
        let mut s = State::new(1);
        s.endpoints.insert(
            "m".into(),
            EndpointHealth {
                open_until_ms: Some(5_000),
                ..Default::default()
            },
        );
        assert_eq!(hold(&s, "m", 1_000, 0), Some(Hold::CircuitOpen));
        assert!(hold(&s, "m", 1_000, 0).unwrap().reroute_now());
        // past the open window with no probe out: free
        assert_eq!(hold(&s, "m", 5_000, 0), None);
    }
}
