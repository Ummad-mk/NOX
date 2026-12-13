//! Checkpoints and bisect (spec 8.8), run by the merge consumer so the integration head cannot move
//! underneath them while agents keep working.
//!
//! Every check carries an *owner*: how many of the merges since the last green checkpoint have to be
//! applied before it must pass. Commit `i` is the head after `i` merges, so commit 0 is the last
//! green checkpoint itself. A task's own checks are owned by its merge (merge `k` is owner `k + 1`),
//! a group's integration checks by the last merge of the group, and the checks of tasks merged
//! before the last green checkpoint by 0. Final acceptance checks have no owner: they cannot be
//! blamed on a single merge. A red checkpoint bisects over the commits `0..=n`, probing each only
//! with the red checks it already owns; the first red commit `i > 0` blames merge `i - 1`. Red
//! already at commit 0 blames nobody: something other than the merges changed, so a human decides.
//!
//! Whatever does not pass is run once more before it counts (`verify_again`), at the checkpoint and
//! in every probe: a timeout or a spawn error is no verdict, and `nox-verify` only reruns plain
//! failures.

use crate::worker::{verify, CheckEnv, Verified};
use nox_exec::git;
use nox_protocol::*;
use std::path::Path;

#[derive(Clone, Debug)]
pub struct MergedStep {
    pub task_id: String,
    pub old_head: String,
    pub new_head: String,
}

#[derive(Clone, Debug)]
pub struct CkptJob {
    pub n: u32,
    /// the head being checked; equals `merges.last().new_head` when `merges` is not empty
    pub commit: String,
    /// merges since the last green checkpoint, oldest first
    pub merges: Vec<MergedStep>,
    pub checks: Vec<(Check, Option<usize>)>,
    /// final acceptance (worktree `_final`) instead of checkpoint `_ckpt-<n>`
    pub final_: bool,
}

#[derive(Clone, Debug)]
pub struct Culprit {
    pub task_id: String,
    /// the head before the culprit's merge
    pub reset_to: String,
    pub failed_check_ids: Vec<String>,
    pub evidence: String,
}

#[derive(Debug)]
pub struct CkptOutcome {
    pub events: Vec<EventPayload>,
    pub passed: bool,
    pub culprit: Option<Culprit>,
    /// why nothing could be blamed (red but no culprit)
    pub unattributed: Option<String>,
}

/// Run `f` in a fresh detached worktree `.nox/worktrees/<name>` at `commit`, then remove it.
fn in_detached<T>(
    root: &Path,
    name: &str,
    commit: &str,
    f: impl FnOnce(&Path) -> T,
) -> Result<T, String> {
    let path = root.join(".nox/worktrees").join(name);
    {
        let _g = git::git_lock();
        if path.exists() {
            let _ = git::worktree_remove(root, &path, true);
            let _ = std::fs::remove_dir_all(&path);
        }
        let _ = git::worktree_prune(root);
        git::worktree_add_detached(root, &path, commit).map_err(|e| e.to_string())?;
    }
    let r = f(&path);
    {
        let _g = git::git_lock();
        let _ = git::worktree_remove(root, &path, true);
        let _ = std::fs::remove_dir_all(&path);
        let _ = git::worktree_prune(root);
    }
    Ok(r)
}

/// Ids that did not pass in the last `ChecksFinished` of `events`: (failed, skipped by fail-fast).
fn not_green(events: &[EventPayload]) -> (Vec<String>, Vec<String>) {
    events
        .iter()
        .rev()
        .find_map(|e| match e {
            EventPayload::ChecksFinished {
                failed_check_ids,
                skipped_check_ids,
                ..
            } => Some((failed_check_ids.clone(), skipped_check_ids.clone())),
            _ => None,
        })
        .unwrap_or_default()
}

/// `verify` at a checkpoint, then once more for whatever did not pass (spec 8.8). A check that
/// passes the second time is recorded as `flaky` and does not gate, as in a task's own run; checks
/// that fail-fast left unrun run for the first time. `verification.flaky_rerun = 0` turns the
/// second run off.
fn verify_again(checks: &[Check], wt: &Path, env: &CheckEnv) -> Verified {
    let first = verify(checks, wt, CheckPhase::Checkpoint, env);
    if first.passed || env.flaky_rerun == 0 {
        return first;
    }
    let (failed, skipped) = not_green(&first.events);
    let again: Vec<Check> = checks
        .iter()
        .filter(|c| failed.iter().chain(&skipped).any(|id| id == c.id()))
        .cloned()
        .collect();
    let mut second = verify(&again, wt, CheckPhase::Checkpoint, env);
    for e in &mut second.events {
        if let EventPayload::CheckFinished {
            check_id, status, ..
        } = e
        {
            if *status == CheckStatus::Pass && failed.contains(check_id) {
                *status = CheckStatus::Flaky;
            }
        }
    }
    let mut events = first.events;
    events.append(&mut second.events);
    Verified {
        events,
        passed: second.passed,
        classified: second.classified,
        output: second.output,
    }
}

pub fn run(root: &Path, env: &CheckEnv, job: &CkptJob) -> CkptOutcome {
    let all: Vec<Check> = job.checks.iter().map(|(c, _)| c.clone()).collect();
    let name = if job.final_ {
        "_final".to_string()
    } else {
        format!("_ckpt-{}", job.n)
    };
    let merged_task_ids: Vec<String> = job.merges.iter().map(|m| m.task_id.clone()).collect();
    let v = match in_detached(root, &name, &job.commit, |wt| verify_again(&all, wt, env)) {
        Ok(v) => v,
        Err(e) => {
            return CkptOutcome {
                events: vec![EventPayload::CheckpointFailed {
                    commit: job.commit.clone(),
                    failed_check_ids: vec![],
                }],
                passed: false,
                culprit: None,
                unattributed: Some(format!("checkpoint worktree: {e}")),
            }
        }
    };
    let mut events = v.events;
    if v.passed {
        events.push(EventPayload::CheckpointPassed {
            commit: job.commit.clone(),
            merged_task_ids,
        });
        return CkptOutcome {
            events,
            passed: true,
            culprit: None,
            unattributed: None,
        };
    }
    let (failed, _) = not_green(&events);
    events.push(EventPayload::CheckpointFailed {
        commit: job.commit.clone(),
        failed_check_ids: failed.clone(),
    });
    let n = job.merges.len();
    let suspects: Vec<(Check, usize)> = job
        .checks
        .iter()
        .filter(|(c, _)| failed.iter().any(|f| f == c.id()))
        .filter_map(|(c, o)| o.map(|o| (c.clone(), o.min(n))))
        .collect();
    if suspects.is_empty() || n == 0 {
        let why = if n == 0 {
            "no merge since the last green checkpoint to blame"
        } else {
            "only acceptance checks failed; they cannot be blamed on one task"
        };
        return CkptOutcome {
            events,
            passed: false,
            culprit: None,
            unattributed: Some(format!("{why} (red: {})", failed.join(", "))),
        };
    }
    // commit `i` is the head after `i` merges; commit 0 is the last green checkpoint
    let commit_at = |i: usize| {
        if i == 0 {
            &job.merges[0].old_head
        } else {
            &job.merges[i - 1].new_head
        }
    };
    // a pass remembered for the last green checkpoint's tree would hide a check that no longer passes
    // there, which is what probing commit 0 is for
    let uncached = CheckEnv {
        cache_dir: None,
        ..env.clone()
    };
    // first commit that fails a red check it already owns (the head, commit `n`, is known red)
    let mut lo = suspects.iter().map(|(_, o)| *o).min().unwrap_or(0);
    let mut hi = n;
    while lo < hi {
        let mid = (lo + hi) / 2;
        let probe: Vec<Check> = suspects
            .iter()
            .filter(|(_, o)| *o <= mid)
            .map(|(c, _)| c.clone())
            .collect();
        let commit = commit_at(mid);
        let probe_env = if mid == 0 { &uncached } else { env };
        let bad = in_detached(root, &format!("_bisect-{mid}"), commit, |wt| {
            !verify_again(&probe, wt, probe_env).passed
        })
        .unwrap_or(true);
        events.push(EventPayload::BisectStep {
            commit: commit.clone(),
            verdict: if bad { "bad" } else { "good" }.into(),
        });
        if bad {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    if lo == 0 {
        events.push(EventPayload::BisectResult {
            culprit_task_id: None,
            culprit_commit: commit_at(0).clone(),
        });
        return CkptOutcome {
            events,
            passed: false,
            culprit: None,
            unattributed: Some(format!(
                "bisect inconclusive: the red checks already fail at the last green checkpoint {}, so no merge is to blame; \
                 the environment may have changed (red: {})",
                &commit_at(0)[..commit_at(0).len().min(8)],
                failed.join(", ")
            )),
        };
    }
    let m = &job.merges[lo - 1];
    events.push(EventPayload::BisectResult {
        culprit_task_id: Some(m.task_id.clone()),
        culprit_commit: m.new_head.clone(),
    });
    CkptOutcome {
        events,
        passed: false,
        culprit: Some(Culprit {
            task_id: m.task_id.clone(),
            reset_to: m.old_head.clone(),
            failed_check_ids: failed,
            evidence: v.output,
        }),
        unattributed: None,
    }
}
