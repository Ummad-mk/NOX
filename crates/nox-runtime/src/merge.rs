//! Serial merge consumer (spec 8.6): one thread, one item at a time, so the integration head only
//! ever moves by fast-forward from the head the item was checked against (I1, I4).
//! base == head → fast-forward; otherwise `rebase --onto <head> <base>` in the attempt worktree,
//! post-rebase checks, fast-forward. Conflicts and red post-rebase checks bounce the item.

use crate::worker::{failure, verify, CheckEnv, Msg};
use nox_exec::{attempt, git};
use nox_protocol::*;
use std::path::PathBuf;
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
}

pub struct MergeCtx {
    pub root: PathBuf,
    pub integration_wt: PathBuf,
    /// head the event log believes in; a different actual head is divergence (or a crash replay)
    pub expected_head: String,
    pub checks: CheckEnv,
    pub tx: Sender<Msg>,
}

pub fn consumer(mut ctx: MergeCtx, rx: Receiver<MergeMsg>) {
    for msg in rx {
        match msg {
            MergeMsg::SetHead(h) => ctx.expected_head = h,
            MergeMsg::Job(job) => {
                let events = merge_one(&mut ctx, &job);
                let _ = ctx.tx.send(Msg::Events {
                    task_id: job.task_id.clone(),
                    attempt: job.attempt,
                    events,
                });
                let _ = ctx.tx.send(Msg::MergeDone {
                    task_id: job.task_id,
                });
            }
        }
    }
}

fn head_of(dir: &std::path::Path) -> String {
    git::rev_parse(dir, "HEAD").unwrap_or_default()
}

fn merge_one(ctx: &mut MergeCtx, job: &MergeJob) -> Vec<EventPayload> {
    let mut ev = Vec::new();
    let actual = head_of(&ctx.integration_wt);
    ev.push(EventPayload::MergeStarted {
        integration_head: ctx.expected_head.clone(),
    });
    if attempt::ensure_worktree_for_branch(&ctx.root, &job.worktree, &job.branch).is_err() {
        ev.push(EventPayload::MergeFailed {
            reason: MergeFailureReason::Conflict,
            details_artifact: None,
        });
        return ev;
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
        return ev;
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
                Err(files)
            }
        };
        match rebased {
            Err(files) => {
                ev.push(EventPayload::RebaseResult {
                    ok: false,
                    conflicting_files: files,
                });
                ev.push(EventPayload::MergeFailed {
                    reason: MergeFailureReason::Conflict,
                    details_artifact: None,
                });
                return ev;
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
            return ev;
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
        }
        _ => {
            // the head cannot have moved (we are the only writer) → treat like a conflict and rerun
            ev.push(EventPayload::MergeFailed {
                reason: MergeFailureReason::Conflict,
                details_artifact: None,
            });
        }
    }
    ev
}
