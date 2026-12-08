//! `pub fn step(state:&State, event:&Event) -> (State, Vec<Command>)`. Total + deterministic. No I/O/clock/RNG.
//! Undefined transitions -> `InvariantViolation` + `RunPaused`, never silently ignored. Unknown events skipped. (NOX spec 2.4/2.5.)

use crate::schedule;
use crate::state::{State, TaskState};
use nox_protocol::*;

fn invariant(s: &mut State, machine: &str, event: &str, detail: &str, out: &mut Vec<Command>) {
    let from = run_str(s.run.status);
    // emit InvariantViolation + pause
    s.paused = true;
    s.run.status = RunStatus::Paused;
    out.push(Command::Notify {
        level: "error".into(),
        message: format!("InvariantViolation {machine} {from} {event} {detail}"),
    });
}

pub fn step(state: &State, event: &Event) -> (State, Vec<Command>) {
    let mut s = state.clone();
    let mut out: Vec<Command> = Vec::new();
    let kind = event.kind();
    s.counters.events = event.seq.max(s.counters.events);

    // unknown future kinds are skipped (forward compatibility)
    if matches!(event.payload, EventPayload::Unknown) {
        return (s, out);
    }

    match &event.payload {
        EventPayload::ProjectInitialized { .. } => {}

        // ---- run ----
        EventPayload::RunCreated { .. } => {
            if s.run.status == RunStatus::Created {
                s.run.status = RunStatus::Designing;
                out.push(call_planner(&s, PlannerKind::Design));
            } else {
                invariant(&mut s, "run", kind, "", &mut out);
            }
        }
        EventPayload::DesignRequested { .. } => match s.run.status {
            RunStatus::Created | RunStatus::Designing => {
                s.run.status = RunStatus::Designing;
                s.run.design_requests += 1;
            }
            _ => invariant(&mut s, "run", kind, "", &mut out),
        },
        EventPayload::DesignReceived {
            lint_errors,
            parsed_artifact,
            ..
        } => {
            if s.run.status != RunStatus::Designing {
                invariant(&mut s, "run", kind, "", &mut out);
            } else if lint_errors.is_empty() {
                // `planner.approve_design = false` is honoured by the runtime emitting `DesignApproved` itself.
                s.run.status = RunStatus::AwaitingDesignApproval;
                out.push(Command::ShowForApproval {
                    design_artifact: parsed_artifact.clone(),
                });
            }
            // invalid → stays `designing`; the runtime counts repair rounds against
            // `planner.max_repair_rounds` and emits `RunPaused` when they are exhausted
        }
        EventPayload::DesignApproved { design_version, .. } => {
            if s.run.status == RunStatus::AwaitingDesignApproval {
                s.run.status = RunStatus::Provisioning;
                s.run.design_version = *design_version;
                out.push(Command::ProvisionIntegration {
                    run_id: s.run.run_id,
                    base_ref: s.integration_head.clone(),
                });
            } else {
                invariant(&mut s, "run", kind, "", &mut out);
            }
        }
        EventPayload::DesignRejected { .. } => {
            if s.run.status == RunStatus::AwaitingDesignApproval {
                s.run.status = RunStatus::Designing;
                out.push(call_planner(&s, PlannerKind::Design));
            } else {
                invariant(&mut s, "run", kind, "", &mut out);
            }
        }
        EventPayload::IntegrationProvisioned {
            branch,
            base_commit,
            ..
        } => {
            s.integration_head = base_commit.clone();
            let _ = branch;
            // provisioning -> decomposing once stubs committed too; wait for StubsCommitted
        }
        EventPayload::StubsCommitted { commit, .. } => {
            s.integration_head = commit.clone();
            if s.run.status == RunStatus::Provisioning {
                s.run.status = RunStatus::Decomposing;
                out.push(call_planner(&s, PlannerKind::Decompose));
            }
        }
        EventPayload::PlanRequested { .. } => {
            s.run.status = RunStatus::Decomposing;
            s.run.plan_requests += 1;
        }
        EventPayload::PlanReceived { lint_errors, .. } => {
            if lint_errors.is_empty() {} /* PlanAccepted follows */
        }
        EventPayload::PlanAccepted {
            plan_artifact,
            task_count,
            ..
        } => {
            let _ = plan_artifact;
            if s.run.status != RunStatus::Decomposing {
                invariant(&mut s, "run", kind, "", &mut out);
            } else {
                s.run.status = RunStatus::Running;
                s.counters.tasks_total = *task_count;
            }
        }
        EventPayload::RunPaused { .. } => {
            s.paused = true;
            s.run.status = RunStatus::Paused;
        }
        EventPayload::RunResumed { .. } => {
            s.paused = false;
            s.run.status = RunStatus::Running;
        }
        EventPayload::RunAborted { .. } => {
            s.run.status = RunStatus::Aborted;
        }
        EventPayload::RunFinished { .. } => {
            s.run.status = RunStatus::Finished;
        }
        EventPayload::InvariantViolation { .. } => {
            s.paused = true;
            s.run.status = RunStatus::Paused;
        }
        EventPayload::IntegrationDiverged { .. } => {
            s.run.status = RunStatus::Failed;
            out.push(Command::Notify {
                level: "error".into(),
                message: "IntegrationDiverged -> needs_human".into(),
            });
        }
        EventPayload::UserCommand { name, .. } => match name {
            UserCommandName::Pause => {
                s.paused = true;
                s.run.status = RunStatus::Paused;
            }
            UserCommandName::Resume => {
                s.paused = false;
                s.run.status = RunStatus::Running;
            }
            UserCommandName::Approve => {
                if s.run.status == RunStatus::AwaitingDesignApproval {
                    s.run.status = RunStatus::Provisioning;
                }
            }
            UserCommandName::Reject => {
                if s.run.status == RunStatus::AwaitingDesignApproval {
                    s.run.status = RunStatus::Designing;
                }
            }
            UserCommandName::Retry => {}
            UserCommandName::Abandon => {}
            UserCommandName::SetLevel => {}
        },

        // ---- task ----
        EventPayload::TaskCreated { .. } => {
            if let Some(id) = &event.task_id {
                s.tasks
                    .entry(id.clone())
                    .or_insert_with(|| TaskState::new(id, TaskKind::Implement, "", 1, vec![]));
                s.counters.tasks_total = s.tasks.len() as u32;
            }
        }
        EventPayload::TaskReady { .. } => {
            if let Some(t) = task_mut(&mut s, event) {
                t.status = TaskStatus::Ready;
            }
        }
        EventPayload::TaskBlocked { .. } => {
            if let Some(t) = task_mut(&mut s, event) {
                t.status = TaskStatus::Blocked;
            }
        }
        EventPayload::TaskUnblocked { .. } => {
            if let Some(id) = &event.task_id {
                let ready = deps_done(&s, id);
                if let Some(t) = s.tasks.get_mut(id) {
                    t.status = if ready {
                        TaskStatus::Ready
                    } else {
                        TaskStatus::Pending
                    };
                }
            }
        }
        EventPayload::ModelSelected {
            model_id, level, ..
        } => {
            if let Some(id) = &event.task_id {
                s.router_decisions.insert(id.clone(), model_id.clone());
                if let Some(t) = s.tasks.get_mut(id) {
                    t.model_id = Some(model_id.clone());
                    t.level = *level;
                }
            }
        }
        EventPayload::TaskDispatched { base_commit, .. } => {
            if let Some(id) = event.task_id.clone() {
                let deps_ok = s
                    .tasks
                    .get(&id)
                    .map(|t| {
                        t.depends_on.iter().all(|d| {
                            s.tasks
                                .get(d)
                                .map(|x| x.status == TaskStatus::Done)
                                .unwrap_or(false)
                        })
                    })
                    .unwrap_or(false);
                if !deps_ok {
                    invariant(
                        &mut s,
                        "task",
                        "TaskDispatched",
                        "dependency not done",
                        &mut out,
                    );
                } else {
                    let run_id = s.run.run_id;
                    if let Some(t) = s.tasks.get_mut(&id) {
                        let attempt = t.attempts_total + 1;
                        t.attempts_total = attempt;
                        t.status = TaskStatus::Running;
                        let branch = format!("nox/R{run_id}/{}-a{attempt}", id.replace('.', "_"));
                        let model_id = t.model_id.clone().unwrap_or_default();
                        t.in_flight = Some(crate::state::AttemptState {
                            attempt,
                            candidate: event.candidate.unwrap_or(1),
                            model_id,
                            base_commit: base_commit.clone(),
                            branch,
                            worktree: String::new(),
                            started_seq: event.seq,
                            last_activity_seq: event.seq,
                            model_selected: true,
                        });
                        out.push(Command::CreateWorktree {
                            task_id: id.clone(),
                            attempt,
                            candidate: event.candidate.unwrap_or(1),
                            base_commit: base_commit.clone(),
                        });
                    }
                }
            }
        }
        EventPayload::WorktreeCreated {
            path,
            branch,
            base_commit,
            ..
        } => {
            if let Some(t) = task_mut(&mut s, event) {
                if let Some(a) = &mut t.in_flight {
                    a.worktree = path.clone();
                    a.branch = branch.clone();
                    a.base_commit = base_commit.clone();
                }
            }
        }
        EventPayload::AttemptStarted { .. } => {
            if let Some(t) = task_mut(&mut s, event) {
                if let Some(a) = &mut t.in_flight {
                    a.last_activity_seq = event.seq;
                }
            }
        }
        EventPayload::AdapterProgress { .. } => {
            if let Some(t) = task_mut(&mut s, event) {
                if let Some(a) = &mut t.in_flight {
                    a.last_activity_seq = event.seq;
                }
            }
        }
        EventPayload::AttemptFinished { status, .. } => {
            if let Some(id) = event.task_id.clone() {
                let mut to_emit = Vec::new();
                if let Some(t) = s.tasks.get_mut(&id) {
                    match status {
                        AdapterRunStatus::Produced => {
                            t.status = TaskStatus::Verifying;
                            let attempt = event.attempt.unwrap_or(1);
                            let cand = event.candidate.unwrap_or(1);
                            to_emit.push(Command::ComputeDiff {
                                task_id: id.clone(),
                                attempt,
                                candidate: cand,
                            });
                            to_emit.push(Command::RunChecks {
                                task_id: id.clone(),
                                attempt,
                                candidate: cand,
                                check_ids: vec![],
                                phase: CheckPhase::PreMerge,
                            });
                        }
                        // timeout|crashed|cancelled|failed -> ladder retry or needs_human; INFRA/ENV not counted (caller emits FailureClassified)
                        AdapterRunStatus::Timeout
                        | AdapterRunStatus::Crashed
                        | AdapterRunStatus::Cancelled
                        | AdapterRunStatus::Failed => {
                            t.in_flight = None;
                            t.status = TaskStatus::Ready; // ladder retry; attempt-counting handled by FailureClassified
                            to_emit.push(Command::DiscardWorktree {
                                task_id: id.clone(),
                                attempt: event.attempt.unwrap_or(1),
                                candidate: event.candidate.unwrap_or(1),
                                delete_branch: true,
                            });
                        }
                    }
                }
                out.extend(to_emit);
            }
        }
        EventPayload::DiffComputed { .. } => {}
        EventPayload::BoundaryViolation { .. } => {
            if let Some(id) = event.task_id.clone() {
                if let Some(t) = s.tasks.get_mut(&id) {
                    t.status = TaskStatus::Ready;
                }
                out.push(Command::DiscardWorktree {
                    task_id: id,
                    attempt: event.attempt.unwrap_or(1),
                    candidate: event.candidate.unwrap_or(1),
                    delete_branch: true,
                });
            }
        }
        EventPayload::ChecksFinished {
            phase, all_passed, ..
        } => {
            if let Some(id) = event.task_id.clone() {
                let mut emit = Vec::new();
                if let Some(t) = s.tasks.get_mut(&id) {
                    if *all_passed {
                        t.status = TaskStatus::Verified;
                        t.in_flight = None;
                        emit.push(Command::EnqueueMerge {
                            task_id: id.clone(),
                            attempt: event.attempt.unwrap_or(1),
                            candidate: event.candidate.unwrap_or(1),
                        });
                    } else {
                        t.status = TaskStatus::Ready;
                        emit.push(Command::DiscardWorktree {
                            task_id: id.clone(),
                            attempt: event.attempt.unwrap_or(1),
                            candidate: event.candidate.unwrap_or(1),
                            delete_branch: true,
                        });
                    }
                    let _ = phase;
                }
                out.extend(emit);
            }
        }
        EventPayload::FailureClassified {
            class, signature, ..
        } => {
            if let Some(id) = event.task_id.clone() {
                // max_attempts_per_task -> needs_human
                let max_att = s.config.max_attempts_per_task.max(1);
                if let Some(t) = s.tasks.get_mut(&id) {
                    let counts = !matches!(
                        class,
                        FailureClass::Infra | FailureClass::Env | FailureClass::Flaky
                    );
                    if counts {
                        t.attempts_counted += 1;
                        s.attempts_run += 1;
                        t.signature_history.push(signature.clone());
                    }
                    if s.attempts_run >= s.config.max_attempts_run.max(1) {
                        s.paused = true;
                        s.run.status = RunStatus::Paused;
                        out.push(Command::Notify {
                            level: "warn".into(),
                            message: "max_attempts_run reached -> paused".into(),
                        });
                    }
                    if counts && t.attempts_counted >= max_att {
                        t.status = TaskStatus::NeedsHuman;
                    } else {
                        t.status = TaskStatus::Ready;
                    }
                }
            }
        }
        EventPayload::LadderAdvanced { .. } => {}
        EventPayload::TaskSplit { children, .. } => {
            if let Some(id) = event.task_id.clone() {
                if let Some(t) = s.tasks.get_mut(&id) {
                    t.status = TaskStatus::Superseded;
                }
                for c in children {
                    s.tasks
                        .entry(c.clone())
                        .or_insert_with(|| TaskState::new(c, TaskKind::Implement, "", 1, vec![]));
                }
                schedule::propagate_blocked(&mut s);
            }
        }

        // ---- merge ----
        EventPayload::MergeQueued { .. } => {
            if let Some(t) = task_mut(&mut s, event) {
                t.status = TaskStatus::Queued;
            }
        }
        EventPayload::MergeStarted { .. } => {
            if let Some(t) = task_mut(&mut s, event) {
                t.status = TaskStatus::Merging;
            }
        }
        EventPayload::RebaseResult { .. } => {}
        EventPayload::MergeSucceeded { new_head, .. } => {
            if let Some(id) = event.task_id.clone() {
                if let Some(t) = s.tasks.get_mut(&id) {
                    t.status = TaskStatus::Done;
                    t.in_flight = None;
                }
                s.integration_head = new_head.clone();
                s.merges_since_checkpoint += 1;
                s.counters.merges_since_checkpoint = s.merges_since_checkpoint;
                s.counters.tasks_done = s
                    .tasks
                    .values()
                    .filter(|t| t.status == TaskStatus::Done)
                    .count() as u32;
                // remove from queue
                s.merge_queue
                    .retain(|m| !(m.task_id == id && m.attempt == event.attempt.unwrap_or(1)));
                schedule::propagate_blocked(&mut s);
                out.push(Command::DiscardWorktree {
                    task_id: id,
                    attempt: event.attempt.unwrap_or(1),
                    candidate: event.candidate.unwrap_or(1),
                    delete_branch: false,
                });
            }
        }
        EventPayload::MergeFailed { reason, .. } => {
            if let Some(id) = event.task_id.clone() {
                if let Some(t) = s.tasks.get_mut(&id) {
                    match reason {
                        MergeFailureReason::Conflict => {
                            t.conflict_requeues += 1;
                            t.status = TaskStatus::Ready; /* not counted */
                        }
                        _ => {
                            t.status = TaskStatus::Ready; /* ladder via FailureClassified(INTEGRATION_FAILURE) */
                        }
                    }
                }
                s.merge_queue.retain(|m| m.task_id != id);
                out.push(Command::DiscardWorktree {
                    task_id: id,
                    attempt: event.attempt.unwrap_or(1),
                    candidate: event.candidate.unwrap_or(1),
                    delete_branch: true,
                });
            }
        }
        EventPayload::CheckpointPassed { commit, .. } => {
            s.merges_since_checkpoint = 0;
            s.counters.merges_since_checkpoint = 0;
            s.counters.last_checkpoint_commit = commit.clone();
        }
        EventPayload::CheckpointFailed { .. } => {
            s.paused = true;
        }
        EventPayload::IntegrationReset {
            invalidated_task_ids,
            requeued_task_ids,
            ..
        } => {
            for id in invalidated_task_ids {
                if let Some(t) = s.tasks.get_mut(id) {
                    t.status = TaskStatus::Pending;
                }
            }
            for id in requeued_task_ids {
                if let Some(t) = s.tasks.get_mut(id) {
                    t.status = TaskStatus::Queued;
                }
            }
            schedule::propagate_blocked(&mut s);
        }

        // ---- resources / routing ----
        EventPayload::ResourceSample {
            free_ram_mb,
            cpu_load_pct,
            ..
        } => {
            s.resource_snapshot.free_ram_mb = *free_ram_mb;
            s.resource_snapshot.cpu_load_pct = *cpu_load_pct;
        }
        EventPayload::ModelCircuitOpened { .. } | EventPayload::ModelCircuitClosed { .. } => {}
        EventPayload::BackoffScheduled { .. } => {}
        EventPayload::LessonsFetched { .. }
        | EventPayload::LessonRecorded { .. }
        | EventPayload::LessonUsed { .. } => {}
        EventPayload::LockAcquired { .. }
        | EventPayload::LockReleased { .. }
        | EventPayload::GrantIssued { .. }
        | EventPayload::GrantReleased { .. }
        | EventPayload::EdgeAdded { .. }
        | EventPayload::ConflictDetected { .. } => {}
        EventPayload::RedValidated { .. }
        | EventPayload::CandidateScored { .. }
        | EventPayload::CritiqueReceived { .. }
        | EventPayload::LevelAdapted { .. } => {}
        EventPayload::ReplanRequested { .. } => {
            s.run.status = RunStatus::Decomposing;
        }
        EventPayload::ReplanApplied { .. } => {
            s.run.replans_used += 1;
            s.run.status = RunStatus::Running;
        }
        EventPayload::ContextBuilt { .. } => {}
        EventPayload::CheckStarted { .. } | EventPayload::CheckFinished { .. } => {}
        EventPayload::BisectStep { .. } | EventPayload::BisectResult { .. } => {}
        _ => { /* any other known event: no-op in Phase-2 core */ }
    }

    // determine finalizing/finished
    if s.run.status == RunStatus::Running {
        let total = s.counters.tasks_total.max(s.tasks.len() as u32);
        if total > 0 && s.tasks.values().all(|t| t.status.is_terminal()) && s.merge_queue.is_empty()
        {
            s.run.status = RunStatus::Finalizing;
            out.push(Command::RunChecks {
                task_id: "__final__".into(),
                attempt: 0,
                candidate: 0,
                check_ids: vec![],
                phase: CheckPhase::Checkpoint,
            });
        }
    }

    // scheduler tick after events that may change dispatchability
    let now = event.ts.clone();
    let _ = kind;
    if matches!(
        event.payload,
        EventPayload::ModelSelected { .. }
            | EventPayload::TaskReady { .. }
            | EventPayload::TaskUnblocked { .. }
            | EventPayload::MergeSucceeded { .. }
            | EventPayload::ResourceSample { .. }
            | EventPayload::RunResumed { .. }
            | EventPayload::PlanAccepted { .. }
            | EventPayload::TaskSplit { .. }
    ) {
        out.extend(schedule::tick(&s, &now));
    }

    (s, out)
}

/// Request ids are deterministic per run: `R<run>-design-<n>` / `R<run>-decompose-<n>`.
pub fn next_request_id(s: &State, kind: PlannerKind) -> String {
    let (name, n) = match kind {
        PlannerKind::Design => ("design", s.run.design_requests),
        PlannerKind::Decompose => ("decompose", s.run.plan_requests),
        _ => ("other", 0),
    };
    format!("R{}-{name}-{}", s.run.run_id, n + 1)
}

fn call_planner(s: &State, kind: PlannerKind) -> Command {
    Command::CallPlanner {
        request_id: next_request_id(s, kind),
        kind,
        prompt_artifact: None,
    }
}

fn task_mut<'a>(s: &'a mut State, event: &Event) -> Option<&'a mut TaskState> {
    s.tasks.get_mut(event.task_id.as_ref()?)
}

fn deps_done(s: &State, id: &str) -> bool {
    s.tasks
        .get(id)
        .map(|t| {
            t.depends_on.iter().all(|d| {
                s.tasks
                    .get(d)
                    .map(|x| x.status == TaskStatus::Done)
                    .unwrap_or(false)
            })
        })
        .unwrap_or(false)
}

fn run_str(r: RunStatus) -> &'static str {
    match r {
        RunStatus::Created => "created",
        RunStatus::Designing => "designing",
        RunStatus::AwaitingDesignApproval => "awaiting_design_approval",
        RunStatus::Provisioning => "provisioning",
        RunStatus::Decomposing => "decomposing",
        RunStatus::AwaitingPlanApproval => "awaiting_plan_approval",
        RunStatus::Running => "running",
        RunStatus::Paused => "paused",
        RunStatus::Finalizing => "finalizing",
        RunStatus::Finished => "finished",
        RunStatus::Failed => "failed",
        RunStatus::Aborted => "aborted",
    }
}
