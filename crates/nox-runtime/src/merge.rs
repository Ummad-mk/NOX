//! Serial merge consumer (spec 8.6): one thread, one item at a time, so the integration head only
//! ever moves by fast-forward from the head the item was checked against (I1, I4).
//! base == head → fast-forward; otherwise `rebase --onto <head> <base>` in the attempt worktree,
//! post-rebase checks, fast-forward. Conflicts and red post-rebase checks bounce the item.

use crate::checkpoint::{self, CkptJob};
use crate::worker::{failure, verify, CheckEnv, Msg};
use nox_exec::{attempt, git};
use nox_protocol::*;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender};

#[derive(Clone, Debug)]
pub struct MergeJob {
    pub task_id: String,
    pub attempt: u32,
    pub branch: String,
    pub worktree: PathBuf,
    pub base_commit: String,
    pub checks: Vec<Check>,
}

pub enum MergeMsg {
    Job(MergeJob),
    /// the integration head was moved by NOX itself (reset); adopt it as the expected head
    SetHead(String),
    Checkpoint(CkptJob),
    /// `git reset --hard` the integration worktree (after `IntegrationReset` is in the log)
    Reset(String),
    /// a culprit was found but no reset follows; merge on
    Continue,
}

pub struct MergeCtx {
    pub root: PathBuf,
    pub integration_wt: PathBuf,
    /// head the event log believes in; a different actual head is divergence (or a crash replay)
    pub expected_head: String,
    pub checks: CheckEnv,
    pub tx: Sender<Msg>,
}

fn reset(ctx: &mut MergeCtx, to: &str) {
    let _g = git::git_lock();
    let _ = git::reset_hard(&ctx.integration_wt, to, &ctx.root.join(".nox/worktrees"));
    ctx.expected_head = to.to_string();
}

pub fn consumer(mut ctx: MergeCtx, rx: Receiver<MergeMsg>) {
    while let Ok(msg) = rx.recv() {
        match msg {
            MergeMsg::SetHead(h) => ctx.expected_head = h,
            MergeMsg::Reset(to) => reset(&mut ctx, &to),
            MergeMsg::Continue => {}
            MergeMsg::Checkpoint(job) => {
                let outcome = checkpoint::run(&ctx.root, &ctx.checks, &job);
                let wait = outcome.culprit.is_some();
                let _ = ctx.tx.send(Msg::Checkpoint {
                    final_: job.final_,
                    outcome,
                });
                if !wait {
                    continue;
                }
                // jobs sent meanwhile were planned against the old head: hand them back
                let mut held = Vec::new();
                loop {
                    match rx.recv() {
                        Ok(MergeMsg::Reset(to)) => {
                            reset(&mut ctx, &to);
                            break;
                        }
                        Ok(MergeMsg::Continue) => break,
                        Ok(MergeMsg::SetHead(h)) => ctx.expected_head = h,
                        Ok(MergeMsg::Job(j)) => held.push(j),
                        Ok(MergeMsg::Checkpoint(_)) => {}
                        Err(_) => return,
                    }
                }
                for j in held {
                    let _ = ctx.tx.send(Msg::MergeDone {
                        task_id: j.task_id,
                        git_error: None,
                    });
                }
            }
            MergeMsg::Job(job) => {
                let out = merge_one(&mut ctx, &job);
                let _ = ctx.tx.send(Msg::Events {
                    task_id: job.task_id.clone(),
                    attempt: job.attempt,
                    events: out.events,
                });
                let _ = ctx.tx.send(Msg::MergeDone {
                    task_id: job.task_id,
                    git_error: out.git_error,
                });
            }
        }
    }
}

fn head_of(dir: &std::path::Path) -> String {
    git::rev_parse(dir, "HEAD").unwrap_or_default()
}

pub struct MergeOutcome {
    pub events: Vec<EventPayload>,
    /// a git failure that is not a content conflict (the queue stops after 3 in a row)
    pub git_error: Option<String>,
}

/// The merged tasks (`nox: <task> attempt <n>` commits in `base..head`) that touched `files`.
pub fn conflict_partners(
    integration_wt: &Path,
    base: &str,
    head: &str,
    files: &[String],
) -> Vec<String> {
    let mut args = vec![
        "log".to_string(),
        "--format=%s".into(),
        format!("{base}..{head}"),
        "--".into(),
    ];
    args.extend(files.iter().cloned());
    let argv: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let mut out: Vec<String> = git::run(integration_wt, &argv)
        .map(|o| {
            o.stdout
                .lines()
                .filter_map(|l| l.strip_prefix("nox: "))
                .filter_map(|l| l.split_whitespace().next())
                .map(|t| t.to_string())
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out.dedup();
    out
}

fn requeue(mut ev: Vec<EventPayload>, why: String) -> MergeOutcome {
    ev.push(EventPayload::MergeFailed {
        reason: MergeFailureReason::Conflict,
        details_artifact: None,
    });
    MergeOutcome {
        events: ev,
        git_error: Some(why),
    }
}

pub fn merge_one(ctx: &mut MergeCtx, job: &MergeJob) -> MergeOutcome {
    let mut ev = Vec::new();
    let actual = head_of(&ctx.integration_wt);
    ev.push(EventPayload::MergeStarted {
        integration_head: ctx.expected_head.clone(),
    });
    if let Err(e) = attempt::ensure_worktree_for_branch(&ctx.root, &job.worktree, &job.branch) {
        return requeue(ev, format!("worktree for {}: {e}", job.branch));
    }
    // a crash may have left a rebase in progress in this worktree
    if job.worktree.join(".git").exists() && !git::conflicted_files(&job.worktree).is_empty() {
        let _ = git::rebase_abort(&job.worktree);
    }
    let tip = head_of(&job.worktree);

    if actual != ctx.expected_head {
        // a crash between the fast-forward and `MergeSucceeded`: the head already holds this tip
        let replayed = !tip.is_empty()
            && tip == actual
            && git::is_ancestor(&ctx.integration_wt, &ctx.expected_head, &actual).unwrap_or(false);
        if replayed {
            ev.push(EventPayload::MergeSucceeded {
                new_head: actual.clone(),
                old_head: ctx.expected_head.clone(),
            });
            ctx.expected_head = actual;
        } else {
            ev.push(EventPayload::IntegrationDiverged {
                expected: ctx.expected_head.clone(),
                actual,
            });
        }
        return MergeOutcome {
            events: ev,
            git_error: None,
        };
    }
    let head = actual;

    if job.base_commit != head {
        let rebased = {
            let _g = git::git_lock();
            let r = git::rebase_onto(&job.worktree, &head, &job.base_commit);
            if r.ok() {
                Ok(())
            } else {
                let files = git::conflicted_files(&job.worktree);
                let _ = git::rebase_abort(&job.worktree);
                Err((files, r.stderr))
            }
        };
        match rebased {
            Err((files, stderr)) if files.is_empty() => {
                return requeue(ev, format!("rebase {}: {}", job.branch, stderr.trim()));
            }
            Err((files, _)) => {
                let partners =
                    conflict_partners(&ctx.integration_wt, &job.base_commit, &head, &files);
                ev.push(EventPayload::RebaseResult {
                    ok: false,
                    conflicting_files: files.clone(),
                });
                ev.push(EventPayload::ConflictDetected {
                    task_id: job.task_id.clone(),
                    files,
                    with_task_ids: partners,
                });
                ev.push(EventPayload::MergeFailed {
                    reason: MergeFailureReason::Conflict,
                    details_artifact: None,
                });
                return MergeOutcome {
                    events: ev,
                    git_error: None,
                };
            }
            Ok(()) => ev.push(EventPayload::RebaseResult {
                ok: true,
                conflicting_files: vec![],
            }),
        }
        // the task was verified against an older head: re-verify on top of the current one
        let v = verify(
            &job.checks,
            &job.worktree,
            CheckPhase::PostRebase,
            &ctx.checks,
        );
        ev.extend(v.events);
        if !v.passed {
            ev.push(EventPayload::MergeFailed {
                reason: MergeFailureReason::PostRebaseCheckFailed,
                details_artifact: None,
            });
            let (sig, excerpt) = v
                .classified
                .map(|c| (c.signature_strict, c.evidence_excerpt))
                .unwrap_or_else(|| ("INTEGRATION_FAILURE".into(), String::new()));
            ev.push(failure(FailureClass::IntegrationFailure, &sig, &excerpt));
            return MergeOutcome {
                events: ev,
                git_error: None,
            };
        }
    }

    let ff = {
        let _g = git::git_lock();
        git::merge_ff_only(&ctx.integration_wt, &job.branch)
    };
    match ff {
        Ok(o) if o.ok() => {
            let new_head = head_of(&ctx.integration_wt);
            ev.push(EventPayload::MergeSucceeded {
                new_head: new_head.clone(),
                old_head: head,
            });
            ctx.expected_head = new_head;
            MergeOutcome {
                events: ev,
                git_error: None,
            }
        }
        // we are the only writer of the integration head, so this is git trouble, not content
        Ok(o) => requeue(
            ev,
            format!("merge --ff-only {}: {}", job.branch, o.stderr.trim()),
        ),
        Err(e) => requeue(ev, format!("merge --ff-only {}: {e}", job.branch)),
    }
}
