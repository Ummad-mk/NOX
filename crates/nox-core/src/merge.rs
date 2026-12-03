//! `merge::next_action` (NOX spec 8.6 serial consumer). Pure over MergeQueueState + git facts as events.

use crate::state::MergeItem;
use nox_protocol::{Command, MergeQueueStatus};

/// Git facts delivered as events (nox-core never inspects git itself).
#[derive(Clone, Debug, Default)]
pub struct MergeGitFacts {
    pub integration_head: String,
    pub branch_tip: String,
    /// rebase result for current item (None = not attempted yet)
    pub rebase_ok: Option<bool>,
    pub conflicting_files: Vec<String>,
    /// post-rebase checks (O1/O2 + O3/O4 + wider) result; None = not run yet
    pub post_rebase_checks_ok: Option<bool>,
    /// pre-merge already validated this base (I1)
    pub pre_merge_validated: bool,
    /// `_integration` worktree exists / branch checkout-able
    pub worktree_ready: bool,
    pub fast_forward_ok: Option<bool>,
}

#[derive(Clone, Debug, Default)]
pub struct MergeQueueState {
    pub queue: Vec<MergeItem>,
    pub integration_head: String,
    pub queue_paused: bool,
    pub post_merge_checks_impacted: bool,
    pub checkpoint_every_merges: u32,
    pub merges_since_checkpoint: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MergeAction {
    Wait,
    /// `ensure a worktree exists for I.branch`
    EnsureWorktree {
        branch: String,
    },
    /// stale base: `git rebase H`
    Rebase {
        onto: String,
    },
    /// after successful rebase run post-rebase checks in order, fail-fast
    RunPostRebaseChecks {
        impacted: bool,
    },
    /// `git merge --ff-only <tip>` in `_integration`
    FastForward {
        tip: String,
    },
    /// conflict policy
    ConflictPolicy {
        conflicting_files: Vec<String>,
    },
    /// post-rebase checks failed -> MergeFailed(post_rebase_check_failed) + ladder
    BouncePostRebase,
    /// integration diverged (should be impossible)
    IntegrationDiverged {
        expected: String,
        actual: String,
    },
    /// after merge: emit MergeSucceeded, update index, maybe checkpoint
    Checkpoint {
        commit: String,
    },
}

/// `merge::next_action(queue_state, facts)`.
pub fn next_action(state: &MergeQueueState, facts: &MergeGitFacts) -> MergeAction {
    if state.queue_paused || state.queue.is_empty() {
        return MergeAction::Wait;
    }
    let item = &state.queue[0];
    let h = &state.integration_head;

    if !facts.worktree_ready {
        return MergeAction::EnsureWorktree {
            branch: item.branch.clone(),
        };
    }

    let base_is_head = item.base_commit == *h;
    let tip = if facts.branch_tip.is_empty() {
        item.base_commit.clone()
    } else {
        facts.branch_tip.clone()
    };

    if base_is_head || facts.rebase_ok == Some(true) {
        // FAST_FORWARD
        if !(base_is_head || facts.pre_merge_validated || facts.rebase_ok == Some(true)) {
            // safety
        }
        // after successful rebase must run post-rebase checks; if base==head pre-merge suffices (I1)
        let need_post_rebase_checks = !base_is_head; // stale base was rebased
        if need_post_rebase_checks && facts.post_rebase_checks_ok.is_none() {
            return MergeAction::RunPostRebaseChecks {
                impacted: state.post_merge_checks_impacted,
            };
        }
        if need_post_rebase_checks && facts.post_rebase_checks_ok == Some(false) {
            return MergeAction::BouncePostRebase;
        }
        match facts.fast_forward_ok {
            None => return MergeAction::FastForward { tip },
            Some(false) => {
                return MergeAction::IntegrationDiverged {
                    expected: h.clone(),
                    actual: tip,
                }
            }
            Some(true) => {
                // merged; maybe checkpoint
                let new_head = if tip.is_empty() {
                    h.clone()
                } else {
                    tip.clone()
                };
                let merged_total = state.merges_since_checkpoint + 1;
                let _ = merged_total;
                return MergeAction::Checkpoint { commit: new_head };
            }
        }
    }

    // base is stale
    if facts.rebase_ok.is_none() {
        return MergeAction::Rebase { onto: h.clone() };
    }
    if facts.rebase_ok == Some(false) {
        return MergeAction::ConflictPolicy {
            conflicting_files: facts.conflicting_files.clone(),
        };
    }
    MergeAction::Wait
}

/// Corresponding command emission (kept separate from pure decision).
pub fn action_to_commands(
    item: &MergeItem,
    action: &MergeAction,
    _state: &MergeQueueState,
) -> Vec<Command> {
    match action {
        MergeAction::Rebase { onto } => vec![Command::RebaseBranch {
            task_id: item.task_id.clone(),
            attempt: item.attempt,
            candidate: item.candidate,
            onto: onto.clone(),
        }],
        MergeAction::FastForward { tip } => vec![Command::FastForwardIntegration {
            branch: item.branch.clone(),
            expected_head: tip.clone(),
        }],
        MergeAction::EnsureWorktree { .. } => vec![], // exec ensures; not a core command in §2.4.1
        MergeAction::RunPostRebaseChecks { .. } => vec![Command::RunChecks {
            task_id: item.task_id.clone(),
            attempt: item.attempt,
            candidate: item.candidate,
            check_ids: vec![],
            phase: nox_protocol::CheckPhase::PostRebase,
        }],
        _ => vec![],
    }
}

pub fn is_bounced(s: MergeQueueStatus) -> bool {
    s == MergeQueueStatus::Bounced
}
