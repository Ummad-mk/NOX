//! Checkpoints and bisect (spec 8.8), run by the merge consumer so the integration head cannot move
//! underneath them while agents keep working.
//!
//! Every check carries an *owner*: the index of the merge after which it must pass (a task's own
//! checks are owned by its merge; a group's integration checks by the last merge of the group;
//! checks of tasks merged before the last green checkpoint by merge 0). Final acceptance checks
//! have no owner: they cannot be blamed on a single merge. A red checkpoint bisects over the merges
//! since the last green one, probing each commit only with the red checks it already owns.

use crate::worker::{verify, CheckEnv};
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

pub fn run(root: &Path, env: &CheckEnv, job: &CkptJob) -> CkptOutcome {
    let all: Vec<Check> = job.checks.iter().map(|(c, _)| c.clone()).collect();
    let name = if job.final_ {
        "_final".to_string()
    } else {
        format!("_ckpt-{}", job.n)
    };
    let merged_task_ids: Vec<String> = job.merges.iter().map(|m| m.task_id.clone()).collect();
    let v = match in_detached(root, &name, &job.commit, |wt| {
        verify(&all, wt, CheckPhase::Checkpoint, env)
    }) {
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
    let failed: Vec<String> = events
        .iter()
        .find_map(|e| match e {
            EventPayload::ChecksFinished {
                failed_check_ids, ..
            } => Some(failed_check_ids.clone()),
            _ => None,
        })
        .unwrap_or_default();
    events.push(EventPayload::CheckpointFailed {
        commit: job.commit.clone(),
        failed_check_ids: failed.clone(),
    });
    let suspects: Vec<(Check, usize)> = job
        .checks
        .iter()
        .filter(|(c, _)| failed.iter().any(|f| f == c.id()))
        .filter_map(|(c, o)| o.map(|o| (c.clone(), o.min(job.merges.len().saturating_sub(1)))))
        .collect();
    if suspects.is_empty() || job.merges.is_empty() {
        let why = if job.merges.is_empty() {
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
    // smallest merge index whose commit fails a red check it already owns (bad at the last index)
    let mut lo = suspects.iter().map(|(_, o)| *o).min().unwrap_or(0);
    let mut hi = job.merges.len() - 1;
    while lo < hi {
        let mid = (lo + hi) / 2;
        let probe: Vec<Check> = suspects
            .iter()
            .filter(|(_, o)| *o <= mid)
            .map(|(c, _)| c.clone())
            .collect();
        let commit = &job.merges[mid].new_head;
        // no owned red check yet at `mid`: it cannot be the culprit's commit
        let bad = !probe.is_empty()
            && in_detached(root, &format!("_bisect-{mid}"), commit, |wt| {
                !verify(&probe, wt, CheckPhase::Checkpoint, env).passed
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
    let m = &job.merges[lo];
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
