//! `pub fn step(state:&State, event:&Event) -> (State, Vec<Command>)`. Total + deterministic. No I/O/clock/RNG.
//! Undefined transitions -> `InvariantViolation` + `RunPaused`, never silently ignored. Unknown events skipped. (NOX spec 2.4/2.5.)
//! Dispatch decisions come from `schedule::tick_with`, which the runtime calls after every batch;
//! `step` only applies transitions and emits the follow-up commands of the event itself.

use crate::schedule;
use crate::state::{MergeItem, MergeRecord, State, TaskState};
use nox_protocol::*;

fn invariant(s: &mut State, machine: &str, event: &str, detail: &str, out: &mut Vec<Command>) {
    let from = run_str(s.run.status);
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
        EventPayload::IntegrationProvisioned { base_commit, .. } => {
            s.integration_head = base_commit.clone();
        }
        EventPayload::StubsCommitted { commit, .. } => {
            s.integration_head = commit.clone();
            s.counters.last_checkpoint_commit = commit.clone();
            if s.run.status == RunStatus::Provisioning {
                s.run.status = RunStatus::Decomposing;
                out.push(call_planner(&s, PlannerKind::Decompose));
            }
        }
        // a split request is about one task; the run goes on without it
        EventPayload::PlanRequested {
            planner_kind: PlannerKind::Split,
            request_id,
            ..
        } => {
            s.run.split_requests += 1;
            if let Some(t) = task_mut(&mut s, event) {
                t.split_request = Some(request_id.clone());
                if !t.status.is_terminal() {
                    t.status = TaskStatus::NeedsHuman;
                }
            }
            schedule::propagate_blocked(&mut s);
        }
        // a replan request stops new dispatch until it is answered (ladder R6)
        EventPayload::PlanRequested {
            planner_kind: PlannerKind::Replan,
            request_id,
            ..
        } => {
            s.run.replan_requests += 1;
            s.run.replan_open = Some(request_id.clone());
            if s.run.status == RunStatus::Running {
                s.run.status = RunStatus::Decomposing;
            }
            if let Some(t) = task_mut(&mut s, event) {
                t.replan_request = Some(request_id.clone());
                if !t.status.is_terminal() {
                    t.status = TaskStatus::NeedsHuman;
                }
            }
            schedule::propagate_blocked(&mut s);
        }
        EventPayload::PlanRequested { .. } => {
            s.run.status = RunStatus::Decomposing;
            s.run.plan_requests += 1;
        }
        EventPayload::PlanReceived { .. } => {}
        EventPayload::PlanAccepted { task_count, .. } => {
            if s.run.status != RunStatus::Decomposing {
                invariant(&mut s, "run", kind, "", &mut out);
            } else {
                s.run.status = RunStatus::Running;
                s.counters.tasks_total = *task_count;
            }
        }
        EventPayload::RunPaused { .. } => {
            s.paused = true;
            if !matches!(
                s.run.status,
                RunStatus::Finished | RunStatus::Failed | RunStatus::Aborted
            ) {
                s.run.status = RunStatus::Paused;
            }
        }
        EventPayload::RunResumed { .. } => {
            s.paused = false;
            if s.run.status == RunStatus::Paused {
                s.run.status = RunStatus::Running;
            }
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
        EventPayload::UserCommand { name, args } => {
            let target = args
                .get("task_id")
                .and_then(|v| v.as_str())
                .map(|x| x.to_string());
            match name {
                UserCommandName::Pause => {
                    s.paused = true;
                    // same guard as RunPaused: a finished run must not come back through resume
                    if !matches!(
                        s.run.status,
                        RunStatus::Finished | RunStatus::Failed | RunStatus::Aborted
                    ) {
                        s.run.status = RunStatus::Paused;
                    }
                }
                UserCommandName::Resume => {
                    s.paused = false;
                    if s.run.status == RunStatus::Paused {
                        s.run.status = RunStatus::Running;
                    }
                }
                UserCommandName::Approve => {}
                UserCommandName::Reject => {}
                UserCommandName::Retry => {
                    let mut reset = false;
                    if let Some(t) = target.as_ref().and_then(|id| s.tasks.get_mut(id)) {
                        if matches!(
                            t.status,
                            TaskStatus::NeedsHuman | TaskStatus::Blocked | TaskStatus::Abandoned
                        ) {
                            t.status = TaskStatus::Pending;
                            t.attempts_counted = 0;
                            t.infra_failures = 0;
                            t.rung = 0;
                            t.signature_history.clear();
                            // the ladder reads these too; keeping them sends the first new
                            // failure straight back to needs_human
                            t.class_counts.clear();
                            t.conflict_requeues = 0;
                            t.split_request = None;
                            reset = true;
                        }
                    }
                    cancel_replan_of(&mut s, target.as_deref());
                    schedule::propagate_blocked(&mut s);
                    schedule::promote_ready(&mut s);
                    // during final acceptance too: else a green final check finishes the run
                    // while the retried task never ran
                    if s.run.status == RunStatus::Failed
                        || (reset && s.run.status == RunStatus::Finalizing)
                    {
                        s.run.status = RunStatus::Running;
                    }
                }
                UserCommandName::Abandon => {
                    cancel_replan_of(&mut s, target.as_deref());
                    if let Some(id) = target {
                        if let Some(t) = s.tasks.get_mut(&id) {
                            if !t.status.is_terminal() {
                                let a = t.in_flight.take();
                                t.status = TaskStatus::Abandoned;
                                t.locks_held.clear();
                                t.granted = false;
                                if let Some(a) = a {
                                    out.push(discard(&id, a.attempt, a.candidate, true));
                                }
                            }
                        }
                        s.merge_queue.retain(|m| m.task_id != id);
                    }
                    schedule::propagate_blocked(&mut s);
                }
                UserCommandName::SetLevel => {
                    let level = args.get("level").and_then(|v| v.as_u64()).unwrap_or(0) as u8;
                    if let Some(t) = target.and_then(|id| s.tasks.get_mut(&id)) {
                        if (1..=5).contains(&level) {
                            t.level = level;
                        }
                    }
                }
            }
        }

        // ---- task ----
        EventPayload::TaskCreated { card, group_id, .. } => {
            if let Some(id) = &event.task_id {
                let mut t = match card {
                    Some(c) => {
                        TaskState::from_card(c, group_id.as_deref().unwrap_or(""), event.seq)
                    }
                    None => TaskState::new(id, TaskKind::Implement, "", 1, vec![]),
                };
                t.seq = event.seq;
                if t.depends_on.is_empty() {
                    t.status = TaskStatus::Ready;
                }
                s.tasks.entry(id.clone()).or_insert(t);
                s.counters.tasks_total = s.tasks.len() as u32;
            }
        }
        EventPayload::TaskReady { reason } => {
            // also the "return to ready without counting" path (hard pause, cancelled attempt)
            if let Some(id) = event.task_id.clone() {
                if let Some(t) = s.tasks.get_mut(&id) {
                    if let Some(a) = t.in_flight.take() {
                        out.push(discard(&id, a.attempt, a.candidate, true));
                    }
                    t.locks_held.clear();
                    t.granted = false;
                    t.status = TaskStatus::Ready;
                    let _ = reason;
                }
                s.merge_queue.retain(|m| m.task_id != id);
                schedule::propagate_blocked(&mut s);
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
                    if t.level == 0 || t.attempts_total == 0 {
                        t.level = *level;
                    }
                }
            }
        }
        EventPayload::GrantIssued { task_id, resources } => {
            if let Some(t) = s.tasks.get_mut(task_id) {
                t.granted = true;
                t.granted_ram_mb = resources
                    .get("ram_mb")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                t.grant_seq = event.seq;
            }
            if let (Some(e), Some(now)) = (
                resources.get("endpoint").and_then(|v| v.as_str()),
                crate::capacity::ts_ms(&event.ts),
            ) {
                let h = s.endpoints.entry(e.to_string()).or_default();
                h.grants.push(now);
                crate::capacity::prune(h, now);
            }
        }
        EventPayload::LockAcquired { task_id, locks } => {
            let holders: Vec<String> = s
                .tasks
                .values()
                .filter(|u| &u.id != task_id && u.locks_held.iter().any(|l| locks.contains(l)))
                .map(|u| u.id.clone())
                .collect();
            if !holders.is_empty() {
                invariant(
                    &mut s,
                    "task",
                    kind,
                    &format!("lock held by {}", holders.join(",")),
                    &mut out,
                );
            } else if let Some(t) = s.tasks.get_mut(task_id) {
                t.locks_held = locks.clone();
            }
        }
        EventPayload::LockReleased { task_id, .. } => {
            if let Some(t) = s.tasks.get_mut(task_id) {
                t.locks_held.clear();
            }
        }
        EventPayload::GrantReleased { task_id } => {
            if let Some(t) = s.tasks.get_mut(task_id) {
                t.granted = false;
            }
        }
        EventPayload::TaskDispatched { base_commit, .. } => {
            if let Some(id) = event.task_id.clone() {
                let deps_ok = deps_done(&s, &id);
                let conflict = s.tasks.get(&id).and_then(|t| {
                    s.tasks
                        .values()
                        .find(|u| {
                            u.id != id && u.is_active() && schedule::conflicts(t, u, &s.config)
                        })
                        .map(|u| u.id.clone())
                });
                if !deps_ok {
                    invariant(
                        &mut s,
                        "task",
                        "TaskDispatched",
                        "dependency not done",
                        &mut out,
                    );
                } else if let Some(other) = conflict {
                    invariant(
                        &mut s,
                        "task",
                        "TaskDispatched",
                        &format!("conflicts with active {other}"),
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
                        let candidate = event.candidate.unwrap_or(1);
                        t.in_flight = Some(crate::state::AttemptState {
                            attempt,
                            candidate,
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
                            candidate,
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
        } => {
            if let Some(t) = task_mut(&mut s, event) {
                if let Some(a) = &mut t.in_flight {
                    a.worktree = path.clone();
                    a.branch = branch.clone();
                    a.base_commit = base_commit.clone();
                }
            }
        }
        EventPayload::AttemptStarted { .. } | EventPayload::AdapterProgress { .. } => {
            let seq = event.seq;
            if let Some(t) = task_mut(&mut s, event) {
                if let Some(a) = &mut t.in_flight {
                    a.last_activity_seq = seq;
                }
            }
        }
        EventPayload::AttemptFinished { status, tokens, .. } => {
            if let Some(e) = endpoint_of(&s, event) {
                let h = s.endpoints.entry(e).or_default();
                if *status != AdapterRunStatus::Crashed {
                    h.failures = 0;
                }
                if let (Some(n), Some(now)) = (tokens, crate::capacity::ts_ms(&event.ts)) {
                    h.tokens.push((now, *n));
                    crate::capacity::prune(h, now);
                }
            }
            // produced → verifying; any other outcome is decided by the FailureClassified that follows
            if *status == AdapterRunStatus::Produced {
                if let Some(t) = task_mut(&mut s, event) {
                    if t.status == TaskStatus::Running {
                        t.status = TaskStatus::Verifying;
                    }
                }
            }
        }
        EventPayload::DiffComputed { .. } | EventPayload::BoundaryViolation { .. } => {}
        EventPayload::ChecksFinished {
            phase, all_passed, ..
        } => {
            if *phase == CheckPhase::PreMerge && *all_passed {
                if let Some(id) = event.task_id.clone() {
                    if let Some(t) = s.tasks.get_mut(&id) {
                        t.status = TaskStatus::Verified;
                        let (a, c) = t
                            .in_flight
                            .as_ref()
                            .map(|a| (a.attempt, a.candidate))
                            .unwrap_or((event.attempt.unwrap_or(1), 1));
                        out.push(Command::EnqueueMerge {
                            task_id: id.clone(),
                            attempt: a,
                            candidate: c,
                        });
                    }
                }
            }
            // failed pre-merge / post-rebase / checkpoint results: FailureClassified or merge events follow
        }
        EventPayload::FailureClassified {
            class,
            signature,
            evidence_excerpt,
        } => {
            if *class == FailureClass::Infra && crate::capacity::endpoint_failure(signature) {
                if let Some(e) = endpoint_of(&s, event) {
                    s.endpoints.entry(e).or_default().failures += 1;
                }
            }
            // spec 2.11.3 / 8.9: an OOM runs fewer agents at once for the rest of the run
            if *class == FailureClass::Oom && s.run.dynamic_cap > 1 {
                s.run.dynamic_cap -= 1;
                out.push(Command::Notify {
                    level: "warn".into(),
                    message: format!(
                        "out of memory: at most {} agent(s) at once from now on",
                        s.run.dynamic_cap
                    ),
                });
            }
            if let Some(id) = event.task_id.clone() {
                let max_att = s.config.max_attempts_per_task.max(1);
                let max_infra = s.config.max_infra_failures.max(1);
                let counts = !matches!(
                    class,
                    FailureClass::Infra | FailureClass::Env | FailureClass::Flaky
                );
                if counts {
                    s.attempts_run += 1;
                }
                let deps_ok = deps_done_in(&s.tasks, &id);
                if let Some(t) = s.tasks.get_mut(&id) {
                    let name = crate::classify::class_name(*class);
                    *t.class_counts.entry(name.to_string()).or_insert(0) += 1;
                    t.last_failure = Some((name.to_string(), evidence_excerpt.clone()));
                    if counts {
                        t.attempts_counted += 1;
                        t.signature_history.push(signature.clone());
                        t.infra_failures = 0;
                    } else if *class == FailureClass::Infra {
                        t.infra_failures += 1;
                    }
                    if let Some(a) = t.in_flight.take() {
                        out.push(discard(&id, a.attempt, a.candidate, true));
                    }
                    t.locks_held.clear();
                    t.granted = false;
                    t.status = if (counts && t.attempts_counted >= max_att)
                        || *class == FailureClass::Env
                        || t.infra_failures >= max_infra
                    {
                        TaskStatus::NeedsHuman
                    } else if deps_ok {
                        TaskStatus::Ready
                    } else {
                        TaskStatus::Pending
                    };
                }
                s.merge_queue.retain(|m| m.task_id != id);
                if s.attempts_run >= s.config.max_attempts_run.max(1) {
                    s.paused = true;
                    s.run.status = RunStatus::Paused;
                    out.push(Command::Notify {
                        level: "warn".into(),
                        message: "max_attempts_run reached -> paused".into(),
                    });
                }
                schedule::propagate_blocked(&mut s);
            }
        }
        EventPayload::LadderAdvanced {
            to_rung, change, ..
        } => {
            // R5: the task moves to the stronger endpoint and may only go to its rank or above
            if let (Some(id), Some(model)) = (
                event.task_id.as_ref(),
                change.get("model").and_then(|v| v.as_str()),
            ) {
                s.router_decisions.insert(id.clone(), model.to_string());
            }
            if let Some(t) = task_mut(&mut s, event) {
                t.rung = *to_rung;
                if let Some(l) = change.get("set_level").and_then(|v| v.as_u64()) {
                    t.level = (l as u8).clamp(1, 5);
                }
                if let Some(model) = change.get("model").and_then(|v| v.as_str()) {
                    t.model_id = Some(model.to_string());
                    t.min_rank = change["min_rank"].as_u64().unwrap_or(0) as u32;
                }
                if change.get("context").and_then(|v| v.as_str()) == Some("wide") {
                    t.wide_context = true;
                }
                if *to_rung >= 7 && !t.status.is_terminal() {
                    t.status = TaskStatus::NeedsHuman;
                }
            }
            schedule::propagate_blocked(&mut s);
        }
        // ladder R4 applied: the children (`TaskCreated{parent}` came first) take the parent's
        // place; whatever depended on it or conflicted with it now refers to all of them
        EventPayload::TaskSplit { children, .. } => {
            if let Some(parent) = event.task_id.clone() {
                if let Some(t) = s.tasks.get_mut(&parent) {
                    t.status = TaskStatus::Superseded;
                    t.split_request = None;
                    t.locks_held.clear();
                    t.granted = false;
                }
                for c in children {
                    s.tasks
                        .entry(c.clone())
                        .or_insert_with(|| TaskState::new(c, TaskKind::Implement, "", 1, vec![]));
                }
                let swap = |list: &mut Vec<String>| {
                    if let Some(i) = list.iter().position(|x| x == &parent) {
                        list.remove(i);
                        for c in children.iter().rev() {
                            if !list.contains(c) {
                                list.insert(i, c.clone());
                            }
                        }
                    }
                };
                for t in s.tasks.values_mut() {
                    if children.contains(&t.id) || t.id == parent {
                        continue;
                    }
                    swap(&mut t.depends_on);
                    swap(&mut t.conflicts_with);
                }
                s.counters.tasks_total = s.tasks.len() as u32;
                schedule::propagate_blocked(&mut s);
                schedule::promote_ready(&mut s);
            }
        }
        EventPayload::EdgeAdded {
            task_id,
            other_id,
            edge_kind,
            reason,
        } => {
            if edge_kind == "conflicts_with" {
                for (a, b) in [(task_id, other_id), (other_id, task_id)] {
                    if let Some(t) = s.tasks.get_mut(a) {
                        if !t.conflicts_with.contains(b) {
                            t.conflicts_with.push(b.clone());
                        }
                    }
                }
                if reason == "merge_conflict_limit" {
                    if let Some(t) = s.tasks.get_mut(task_id) {
                        if t.hard_edges == 0 || t.conflict_requeues > 0 {
                            t.hard_edges += 1;
                        }
                        t.conflict_requeues = 0;
                    }
                }
            } else if let Some(t) = s.tasks.get_mut(task_id) {
                if !t.depends_on.contains(other_id) && other_id != task_id {
                    t.depends_on.push(other_id.clone());
                }
                if reason == "merge_conflict_limit" {
                    t.hard_edges += 1;
                    t.conflict_requeues = 0;
                }
                if reason == "stub_not_implemented" {
                    // missing dependency, not a model error: discard without counting (spec 8.4 step 7)
                    if let Some(a) = t.in_flight.take() {
                        out.push(discard(task_id, a.attempt, a.candidate, true));
                    }
                    t.locks_held.clear();
                    t.granted = false;
                    t.status = TaskStatus::Pending;
                }
            }
            if let Some(t) = s.tasks.get(task_id) {
                if t.status == TaskStatus::Ready && !deps_done(&s, task_id) {
                    s.tasks.get_mut(task_id).unwrap().status = TaskStatus::Pending;
                }
            }
            schedule::propagate_blocked(&mut s);
        }
        EventPayload::ConflictDetected { .. } => {}

        // ---- merge ----
        EventPayload::MergeQueued { .. } => {
            if let Some(id) = event.task_id.clone() {
                let seq = event.seq;
                if let Some(t) = s.tasks.get_mut(&id) {
                    t.status = TaskStatus::Queued;
                    // the agent is done: locks and grant are released here (spec 8.4 step 9)
                    t.locks_held.clear();
                    t.granted = false;
                    if let Some(a) = &t.in_flight {
                        if !s.merge_queue.iter().any(|m| m.task_id == id) {
                            s.merge_queue.push(MergeItem {
                                task_id: id.clone(),
                                attempt: a.attempt,
                                candidate: a.candidate,
                                branch: a.branch.clone(),
                                base_commit: a.base_commit.clone(),
                                enqueued_seq: seq,
                                rebase_count: 0,
                                status: MergeQueueStatus::Queued,
                            });
                        }
                    }
                }
            }
        }
        EventPayload::MergeStarted { .. } => {
            if let Some(id) = event.task_id.clone() {
                if let Some(t) = s.tasks.get_mut(&id) {
                    t.status = TaskStatus::Merging;
                }
                for m in s.merge_queue.iter_mut().filter(|m| m.task_id == id) {
                    m.status = MergeQueueStatus::Rebasing;
                }
            }
        }
        EventPayload::RebaseResult { ok, .. } => {
            if let Some(id) = event.task_id.clone() {
                for m in s.merge_queue.iter_mut().filter(|m| m.task_id == id) {
                    if *ok {
                        m.rebase_count += 1;
                        m.status = MergeQueueStatus::Checking;
                    }
                }
            }
        }
        EventPayload::MergeSucceeded { new_head, old_head } => {
            if let Some(id) = event.task_id.clone() {
                if s.integration_head != *old_head && !s.integration_head.is_empty() {
                    invariant(
                        &mut s,
                        "merge",
                        kind,
                        "old_head != integration head (I4)",
                        &mut out,
                    );
                }
                let mut rec = None;
                if let Some(t) = s.tasks.get_mut(&id) {
                    t.status = TaskStatus::Done;
                    if let Some(a) = t.in_flight.take() {
                        out.push(discard(&id, a.attempt, a.candidate, false));
                        rec = Some(MergeRecord {
                            task_id: id.clone(),
                            attempt: a.attempt,
                            branch: a.branch,
                            old_head: old_head.clone(),
                            new_head: new_head.clone(),
                        });
                    }
                    t.locks_held.clear();
                    t.granted = false;
                }
                if let Some(r) = rec {
                    s.merged.push(r);
                }
                s.integration_head = new_head.clone();
                s.merges_since_checkpoint += 1;
                s.counters.merges_since_checkpoint = s.merges_since_checkpoint;
                s.merge_queue.retain(|m| m.task_id != id);
                schedule::promote_ready(&mut s);
                schedule::propagate_blocked(&mut s);
                s.counters.tasks_done = done_count(&s);
            }
        }
        EventPayload::MergeFailed { reason, .. } => {
            if let Some(id) = event.task_id.clone() {
                let limit = s.config.conflict_requeue_limit;
                if let Some(t) = s.tasks.get_mut(&id) {
                    if *reason == MergeFailureReason::Conflict {
                        // re-run from the new head; not counted (spec 8.6 CONFLICT_POLICY)
                        t.conflict_requeues += 1;
                        if let Some(a) = t.in_flight.take() {
                            out.push(discard(&id, a.attempt, a.candidate, true));
                        }
                        t.status = if t.hard_edges > 0 && t.conflict_requeues > limit {
                            TaskStatus::NeedsHuman
                        } else {
                            TaskStatus::Pending
                        };
                    }
                    // post-rebase failure: FailureClassified(INTEGRATION_FAILURE) follows
                }
                s.merge_queue.retain(|m| m.task_id != id);
                schedule::promote_ready(&mut s);
                schedule::propagate_blocked(&mut s);
            }
        }
        EventPayload::CheckpointPassed {
            commit,
            merged_task_ids,
        } => {
            // retained branches of the included tasks can go (spec 8.8 step 2)
            let (included, rest): (Vec<MergeRecord>, Vec<MergeRecord>) = s
                .merged
                .drain(..)
                .partition(|r| merged_task_ids.contains(&r.task_id));
            for r in &included {
                out.push(discard(&r.task_id, r.attempt, 1, true));
            }
            s.merged = rest;
            s.merges_since_checkpoint = s.merged.len() as u32;
            s.counters.merges_since_checkpoint = s.merges_since_checkpoint;
            s.counters.last_checkpoint_commit = commit.clone();
        }
        EventPayload::CheckpointFailed { .. } => {}
        EventPayload::IntegrationReset {
            to_commit,
            invalidated_task_ids,
            requeued_task_ids,
        } => {
            let keep: usize = s
                .merged
                .iter()
                .position(|r| r.old_head == *to_commit)
                .unwrap_or(s.merged.len());
            let dropped: Vec<MergeRecord> = s.merged.split_off(keep);
            s.integration_head = to_commit.clone();
            // a red final acceptance sends the run back to work
            if s.run.status == RunStatus::Finalizing {
                s.run.status = RunStatus::Running;
            }
            for id in invalidated_task_ids {
                if let Some(t) = s.tasks.get_mut(id) {
                    if let Some(a) = t.in_flight.take() {
                        out.push(discard(id, a.attempt, a.candidate, true));
                    } else if let Some(r) = dropped.iter().find(|r| &r.task_id == id) {
                        out.push(discard(id, r.attempt, 1, true));
                    }
                    t.locks_held.clear();
                    t.granted = false;
                    t.status = TaskStatus::Pending;
                }
                s.merge_queue.retain(|m| &m.task_id != id);
            }
            let seq = event.seq;
            for id in requeued_task_ids {
                if let Some(r) = dropped.iter().find(|r| &r.task_id == id) {
                    if let Some(t) = s.tasks.get_mut(id) {
                        t.status = TaskStatus::Queued;
                        t.in_flight = Some(crate::state::AttemptState {
                            attempt: r.attempt,
                            candidate: 1,
                            model_id: t.model_id.clone().unwrap_or_default(),
                            base_commit: r.old_head.clone(),
                            branch: r.branch.clone(),
                            worktree: String::new(),
                            started_seq: seq,
                            last_activity_seq: seq,
                            model_selected: true,
                        });
                    }
                    s.merge_queue.push(MergeItem {
                        task_id: id.clone(),
                        attempt: r.attempt,
                        candidate: 1,
                        branch: r.branch.clone(),
                        base_commit: r.old_head.clone(),
                        enqueued_seq: seq,
                        rebase_count: 0,
                        status: MergeQueueStatus::Queued,
                    });
                }
            }
            s.merges_since_checkpoint = s.merged.len() as u32;
            s.counters.merges_since_checkpoint = s.merges_since_checkpoint;
            schedule::propagate_blocked(&mut s);
            s.counters.tasks_done = done_count(&s);
        }

        // ---- resources / routing ----
        EventPayload::ResourceSample {
            free_ram_mb,
            cpu_load_pct,
            ..
        } => {
            s.resource_snapshot.free_ram_mb = *free_ram_mb;
            s.resource_snapshot.sample_seq = event.seq;
            s.resource_snapshot.cpu_load_pct = *cpu_load_pct;
        }
        EventPayload::ModelCircuitOpened { model_id } => {
            if let Some(now) = crate::capacity::ts_ms(&event.ts) {
                let until = now + s.config.circuit_open_s as i64 * 1000;
                s.endpoints
                    .entry(model_id.clone())
                    .or_default()
                    .open_until_ms = Some(until);
            }
        }
        EventPayload::ModelCircuitClosed { model_id } => {
            let h = s.endpoints.entry(model_id.clone()).or_default();
            h.open_until_ms = None;
            h.failures = 0;
        }
        EventPayload::BackoffScheduled {
            target, delay_ms, ..
        } => {
            if let Some(now) = crate::capacity::ts_ms(&event.ts) {
                let h = s.endpoints.entry(target.clone()).or_default();
                h.backoff_until_ms = h.backoff_until_ms.max(now + *delay_ms as i64);
            }
        }
        EventPayload::LessonsFetched { .. }
        | EventPayload::LessonRecorded { .. }
        | EventPayload::LessonUsed { .. } => {}
        EventPayload::RedValidated { .. }
        | EventPayload::CandidateScored { .. }
        | EventPayload::CritiqueReceived { .. }
        | EventPayload::LevelAdapted { .. } => {}
        EventPayload::ReplanRequested { .. } => {
            s.run.status = RunStatus::Decomposing;
        }
        // the new tasks (`TaskCreated` came first) take the place of everything not finished and
        // not frozen; the run is quiet, so none of those has work in flight
        EventPayload::ReplanApplied {
            frozen_task_ids,
            new_task_ids,
            ..
        } => {
            s.run.replans_used += 1;
            s.run.replan_open = None;
            for t in s.tasks.values_mut() {
                if !t.status.is_terminal()
                    && !t.is_active()
                    && !frozen_task_ids.contains(&t.id)
                    && !new_task_ids.contains(&t.id)
                {
                    t.status = TaskStatus::Superseded;
                    t.split_request = None;
                    t.replan_request = None;
                }
            }
            s.counters.tasks_total = s.tasks.len() as u32;
            if s.run.status == RunStatus::Decomposing {
                s.run.status = RunStatus::Running;
            }
            schedule::propagate_blocked(&mut s);
            schedule::promote_ready(&mut s);
        }
        EventPayload::ContextBuilt { .. } => {}
        EventPayload::CheckStarted { .. } | EventPayload::CheckFinished { .. } => {}
        EventPayload::BisectStep { .. } | EventPayload::BisectResult { .. } => {}
        EventPayload::Unknown => {}
    }

    // all tasks terminal and nothing queued → finalizing (final acceptance)
    if s.run.status == RunStatus::Running
        && !s.tasks.is_empty()
        && s.tasks.values().all(|t| t.status.is_terminal())
        && s.merge_queue.is_empty()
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

/// `R<run>-replan-<n>`: the id of the next replan request.
pub fn next_replan_request_id(s: &State) -> String {
    format!("R{}-replan-{}", s.run.run_id, s.run.replan_requests + 1)
}

/// `nox retry` / `nox abandon` on the task that asked for a replan cancels the request, so a
/// replan nobody answers never locks the run.
fn cancel_replan_of(s: &mut State, task: Option<&str>) {
    let Some(t) = task.and_then(|id| s.tasks.get_mut(id)) else {
        return;
    };
    if t.replan_request.take().is_some() {
        s.run.replan_open = None;
        if s.run.status == RunStatus::Decomposing {
            s.run.status = RunStatus::Running;
        }
    }
}

/// `R<run>-split-<task>-<n>`: the id of the next split request, for `task_id`.
pub fn next_split_request_id(s: &State, task_id: &str) -> String {
    format!(
        "R{}-split-{task_id}-{}",
        s.run.run_id,
        s.run.split_requests + 1
    )
}

fn call_planner(s: &State, kind: PlannerKind) -> Command {
    Command::CallPlanner {
        request_id: next_request_id(s, kind),
        kind,
        prompt_artifact: None,
    }
}

fn discard(task_id: &str, attempt: u32, candidate: u32, delete_branch: bool) -> Command {
    Command::DiscardWorktree {
        task_id: task_id.to_string(),
        attempt,
        candidate,
        delete_branch,
    }
}

fn done_count(s: &State) -> u32 {
    s.tasks
        .values()
        .filter(|t| t.status == TaskStatus::Done)
        .count() as u32
}

fn task_mut<'a>(s: &'a mut State, event: &Event) -> Option<&'a mut TaskState> {
    s.tasks.get_mut(event.task_id.as_ref()?)
}

/// The endpoint the event's task is running on (its live attempt, else its routing).
fn endpoint_of(s: &State, event: &Event) -> Option<String> {
    let t = s.tasks.get(event.task_id.as_ref()?)?;
    t.in_flight
        .as_ref()
        .map(|a| a.model_id.clone())
        .filter(|m| !m.is_empty())
        .or_else(|| t.model_id.clone())
}

fn deps_done(s: &State, id: &str) -> bool {
    deps_done_in(&s.tasks, id)
}

fn deps_done_in(tasks: &std::collections::BTreeMap<String, TaskState>, id: &str) -> bool {
    tasks
        .get(id)
        .map(|t| {
            t.depends_on.iter().all(|d| {
                tasks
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
