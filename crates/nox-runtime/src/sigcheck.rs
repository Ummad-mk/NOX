//! O3 `signature` checks against the design's contracts (spec 2.3.3, Phase 5 requirement 6).

use nox_protocol::{CheckStatus, Contract};
use nox_verify::SigCheck;
use std::path::Path;

/// The design's contracts; a `signature` check names one by id.
pub struct DesignContracts(pub Vec<Contract>);

impl SigCheck for DesignContracts {
    fn check(&self, contract: &str, worktree: &Path) -> (CheckStatus, String) {
        let Some(c) = self.0.iter().find(|c| c.id == contract) else {
            return (
                CheckStatus::Skipped,
                format!("contract {contract} is not in the design"),
            );
        };
        match nox_index::check_signature(c, worktree) {
            nox_index::Verdict::Pass => (CheckStatus::Pass, String::new()),
            nox_index::Verdict::Fail(m) => (CheckStatus::Fail, format!("contract {contract}: {m}")),
            nox_index::Verdict::Skipped(m) => (CheckStatus::Skipped, m),
        }
    }
}
