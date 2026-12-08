//! Resource ledger (NOX spec 8.3), pure: what a grant costs and whether it fits.
//!
//! - `available_ram = last sample − Σ ram_mb of grants issued after that sample` (grants older
//!   than the sample are already in it);
//! - a local endpoint's grant costs `ram_per_1k_ctx_mb × effective_ctx / 1000`, plus `ram_base_mb`
//!   when the endpoint has no other active grant (the model must be loaded); cloud grants cost 0;
//! - `effective_ctx = context_window_tokens / slots` (the server divides its context among slots).

use crate::state::{EndpointKind, State};

/// RAM still free for new grants.
pub fn available_ram(state: &State) -> u64 {
    let since = state.resource_snapshot.sample_seq;
    let pending: u64 = state
        .tasks
        .values()
        .filter(|t| t.granted && t.grant_seq > since)
        .map(|t| t.granted_ram_mb)
        .sum();
    state.resource_snapshot.free_ram_mb.saturating_sub(pending)
}

/// Active grants on `endpoint`.
pub fn active_grants(state: &State, endpoint: &str) -> usize {
    state
        .tasks
        .values()
        .filter(|t| t.granted && t.model_id.as_deref() == Some(endpoint))
        .count()
}

/// RAM one more grant on `endpoint` needs; `others` = grants on it already made this tick.
pub fn grant_ram(state: &State, endpoint: &str, others: usize) -> u64 {
    let Some(e) = state.config.endpoints.get(endpoint) else {
        return 0;
    };
    if e.kind == EndpointKind::Cloud {
        return 0;
    }
    let slots = state
        .config
        .endpoint_slots
        .get(endpoint)
        .copied()
        .unwrap_or(1)
        .max(1) as u64;
    let effective_ctx = e.context_window_tokens / slots;
    let kv = e.ram_per_1k_ctx_mb * effective_ctx / 1000;
    if active_grants(state, endpoint) + others == 0 {
        kv + e.ram_base_mb
    } else {
        kv
    }
}

/// Every ready task with a selected endpoint is held back by RAM alone (nothing else would let
/// it start once RAM frees up).
pub fn waiting_for_ram(state: &State) -> bool {
    let needs: Vec<u64> = state
        .tasks
        .values()
        .filter(|t| t.in_flight.is_none() && t.ready(&state.tasks))
        .filter_map(|t| t.model_id.as_deref().map(|m| grant_ram(state, m, 0)))
        .collect();
    !needs.is_empty() && needs.iter().all(|n| !ram_fits(state, 0, *n))
}

/// `available − (granted this tick + need) ≥ min_free_ram_mb`.
pub fn ram_fits(state: &State, granted_this_tick: u64, need: u64) -> bool {
    available_ram(state)
        >= granted_this_tick
            .saturating_add(need)
            .saturating_add(state.config.min_free_ram_mb)
}
