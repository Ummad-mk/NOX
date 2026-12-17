//! nox-core: PURE reducer, DAG, plan linter, failure classifier, ladder, scheduler, merge-queue. No I/O. (NOX spec 1.6 + 2.4.)

pub mod classify;
pub mod normalize;

/// Re-export shared types (nox-core depends only on nox-protocol + non-I/O regex/blake3/toml/serde).
pub use nox_protocol;

pub mod capacity;
pub mod design;
pub mod globs;
pub mod inflight;
pub mod invariants;
pub mod ladder;
pub mod ledger;
pub mod plan;
pub mod replan;
pub mod schedule;
pub mod split;
pub mod state;
pub mod step;
pub use state::State;
pub use step::step;
