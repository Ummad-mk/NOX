//! Escalation ladder (NOX spec 2.11.3). `ladder::next` pure. Termination property tested.

use nox_protocol::{FailureClass, TaskCard};

/// Rungs R0..R7.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rung {
    R0,
    R1,
    R2,
    R3,
    R4,
    R5,
    R6,
    R7,
}

/// Per-task ladder state (pure data).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaskLadderState {
    pub rung: u8,
    pub level: u8,
    pub attempts_counted: u32,
    pub max_attempts_per_task: u32,
    pub max_split_depth: u32,
    pub split_depth: u32,
    pub max_replans_per_run: u32,
    pub replans_used: u32,
    /// recent `signature_strict` values (counted attempts only)
    pub signature_history: Vec<String>,
    /// e.g. FIX_FORMAT applied once at R0
    pub r0_used: bool,
    /// per class second-time tracking
    pub integration_failures: u32,
    pub boundary_violations: u32,
    pub timeout_used_r1: bool,
    pub oom_used_r1: bool,
    /// model escalation
    pub current_model_rank: u32,
    pub max_model_rank: u32,
    pub edit_format: nox_protocol::EditFormat,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct LadderConfig {
    pub max_attempts_per_task: u32,
    pub max_split_depth: u32,
    pub max_replans_per_run: u32,
    pub has_stronger_model: bool,
    pub max_model_rank: u32,
    pub current_model_rank: u32,
    /// the runtime cannot split a task (R4) / replan the run (R6) yet: those rungs are skipped
    pub no_split: bool,
    pub no_replan: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LadderDecision {
    pub rung: Rung,
    /// counted against max_attempts_per_task?
    pub counted: bool,
    pub change: LadderChange,
    /// terminal needs_human
    pub needs_human: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LadderChange {
    pub level_delta: i8,
    pub set_level: Option<u8>,
    pub switch_edit_format: Option<nox_protocol::EditFormat>,
    pub rebuild_context_wide: bool,
    pub split: bool,
    pub escalate_model: bool,
    pub replan: bool,
    pub add_previous_failure: bool,
    pub add_lessons: bool,
    pub add_integration_context: bool,
    pub env_fix: bool,
    pub backoff_infra: bool,
    pub flaky_rerun: bool,
    pub diagnose_planner: bool,
    pub note: Option<String>,
}

/// `ladder::next` (NOX spec 2.11.3). Pure. `signature` = `signature_strict`.
pub fn next(
    state: &TaskLadderState,
    class: FailureClass,
    signature: &str,
    _task: &TaskCard,
    cfg: &LadderConfig,
) -> LadderDecision {
    let mut s = state.clone();

    // counted-attempt bookkeeping: this failure counts unless INFRA/ENV(conflict handled by caller)
    let counts = !matches!(
        class,
        FailureClass::Infra | FailureClass::Env | FailureClass::Flaky
    );
    if counts {
        s.attempts_counted += 1;
        s.signature_history.push(signature.to_string());
    }

    // hard cap: max_attempts_per_task -> needs_human regardless of rung
    let max_att = if cfg.max_attempts_per_task > 0 {
        cfg.max_attempts_per_task
    } else {
        s.max_attempts_per_task.max(1)
    };
    if s.attempts_counted >= max_att {
        return LadderDecision {
            rung: Rung::R7,
            counted: counts,
            change: LadderChange::default(),
            needs_human: true,
        };
    }

    // loop detection (counted attempts only)
    let hist = &s.signature_history;
    let len = hist.len();
    let total_3 = len >= 3
        && hist[len - 1] == hist[len - 2]
        && hist[len - 2] == hist[len - 3]
        && hist[len - 1] == signature;
    let consecutive_2 = len >= 2 && hist[len - 1] == hist[len - 2];
    let count_total = hist.iter().filter(|h| *h == &signature.to_string()).count();

    // class -> starting rung + special handling (2.11.3 table)
    let mut rung = match class {
        FailureClass::EditApplyFailed => {
            if !s.r0_used {
                Rung::R0
            } else if s.edit_format == nox_protocol::EditFormat::WholeFile {
                Rung::R2
            } else {
                Rung::R1
            }
        }
        FailureClass::ContextMissing => Rung::R3,
        FailureClass::ContractMismatch => Rung::R1,
        FailureClass::BoundaryViolation => {
            s.boundary_violations += 1;
            if s.boundary_violations >= 2 {
                Rung::R2
            } else {
                Rung::R1
            }
        }
        FailureClass::TaskTooLarge => Rung::R4,
        FailureClass::Timeout => {
            if s.timeout_used_r1 {
                Rung::R4
            } else {
                s.timeout_used_r1 = true;
                Rung::R1
            }
        }
        FailureClass::Oom => {
            if s.oom_used_r1 {
                Rung::R4
            } else {
                s.oom_used_r1 = true;
                Rung::R1
            }
        }
        FailureClass::Env => Rung::R1, // EnvFix handled by runtime; not counted (see `counted=false` at return)
        FailureClass::Infra => Rung::R1, // Backoff; not counted
        FailureClass::Flaky => Rung::R1, // Rerun
        FailureClass::IntegrationFailure => {
            s.integration_failures += 1;
            if s.integration_failures >= 2 {
                Rung::R6
            } else {
                Rung::R1
            }
        }
        FailureClass::Unknown => Rung::R1,
        FailureClass::Syntax
        | FailureClass::Type
        | FailureClass::TestAssert
        | FailureClass::ImportMissing => Rung::R1,
    };

    // loop detection adjustments
    if total_3 || count_total >= 3 {
        // jump straight to R4 (or R5 if split depth maxed)
        rung = if s.split_depth >= cfg.max_split_depth.max(s.max_split_depth) {
            Rung::R5
        } else {
            Rung::R4
        };
    } else if consecutive_2 {
        // skip remaining tries of current rung type; advance
        rung = advance(rung);
    }

    // skip inapplicable rungs
    rung = skip_inapplicable(rung, &s, cfg);

    let change = match rung {
        Rung::R0 => {
            s.r0_used = true;
            LadderChange {
                switch_edit_format: Some(next_safer_format(s.edit_format)),
                add_previous_failure: true,
                ..Default::default()
            }
        }
        Rung::R1 => LadderChange {
            add_previous_failure: true,
            ..Default::default()
        },
        Rung::R2 => LadderChange {
            add_previous_failure: true,
            set_level: Some((s.level + 1).min(5)),
            level_delta: 1,
            ..Default::default()
        },
        Rung::R3 => LadderChange {
            rebuild_context_wide: true,
            add_previous_failure: true,
            add_lessons: true,
            ..Default::default()
        },
        Rung::R4 => LadderChange {
            split: true,
            ..Default::default()
        },
        Rung::R5 => LadderChange {
            escalate_model: true,
            set_level: None,
            ..Default::default()
        },
        Rung::R6 => LadderChange {
            replan: true,
            ..Default::default()
        },
        Rung::R7 => LadderChange::default(),
    };

    // UNKNOWN: R1 then one planner diagnose then R2...
    let change = if class == FailureClass::Unknown && rung == Rung::R2 {
        LadderChange {
            diagnose_planner: true,
            ..change
        }
    } else {
        change
    };

    let counted = counts && rung != Rung::R7;

    LadderDecision {
        rung,
        counted,
        change,
        needs_human: rung == Rung::R7,
    }
}

fn advance(r: Rung) -> Rung {
    match r {
        Rung::R0 => Rung::R1,
        Rung::R1 => Rung::R2,
        Rung::R2 => Rung::R3,
        Rung::R3 => Rung::R4,
        Rung::R4 => Rung::R5,
        Rung::R5 => Rung::R6,
        Rung::R6 => Rung::R7,
        Rung::R7 => Rung::R7,
    }
}

fn skip_inapplicable(r: Rung, s: &TaskLadderState, cfg: &LadderConfig) -> Rung {
    let mut r = r;
    // R2 when level already 5 -> skip
    if r == Rung::R2 && s.level >= 5 {
        r = advance(r);
    }
    // R4 when at max split depth, or when the runtime cannot split -> skip
    if r == Rung::R4
        && (cfg.no_split || s.split_depth >= cfg.max_split_depth.max(s.max_split_depth))
    {
        r = advance(r);
    }
    // R5 when no stronger model -> skip
    if r == Rung::R5
        && !cfg.has_stronger_model
        && s.current_model_rank >= s.max_model_rank.max(cfg.max_model_rank)
    {
        r = advance(r);
    }
    // R6 when max replans, or when the runtime cannot replan -> skip
    if r == Rung::R6
        && (cfg.no_replan || s.replans_used >= cfg.max_replans_per_run.max(s.max_replans_per_run))
    {
        r = advance(r);
    }
    r
}

fn next_safer_format(f: nox_protocol::EditFormat) -> nox_protocol::EditFormat {
    // unified_diff -> search_replace -> whole_file
    match f {
        nox_protocol::EditFormat::UnifiedDiff => nox_protocol::EditFormat::SearchReplace,
        nox_protocol::EditFormat::SearchReplace => nox_protocol::EditFormat::WholeFile,
        nox_protocol::EditFormat::WholeFile => nox_protocol::EditFormat::WholeFile,
    }
}

/// **Default progression:** R1 -> R2(<=5) -> R3 -> R4 -> R5 -> R6 -> R7. `next_after` helper.
pub fn progression() -> [Rung; 6] {
    [Rung::R1, Rung::R2, Rung::R3, Rung::R4, Rung::R5, Rung::R6]
}

/// The stronger endpoint R5 would move `t` to: the lowest rank above the task's current one among
/// the endpoints that accept its kind (ties by id). Static: a circuit that is open right now only
/// delays the grant, the scheduler already waits or reroutes for that.
pub fn stronger_endpoint<'a>(
    t: &crate::state::TaskState,
    cfg: &'a crate::state::CoreConfig,
) -> Option<(&'a str, &'a crate::state::EndpointCfg)> {
    let kind = kind_name(t.kind);
    let current = current_rank(t, cfg);
    cfg.endpoints
        .iter()
        .filter(|(_, e)| e.rank > current && (e.kinds.is_empty() || e.kinds.contains(&kind)))
        .min_by(|(ia, a), (ib, b)| (a.rank, ia).cmp(&(b.rank, ib)))
        .map(|(id, e)| (id.as_str(), e))
}

/// Rank the task is at: its backend's, or the floor an earlier escalation set, whichever is higher.
fn current_rank(t: &crate::state::TaskState, cfg: &crate::state::CoreConfig) -> u32 {
    t.model_id
        .as_ref()
        .and_then(|m| cfg.endpoints.get(m))
        .map_or(0, |e| e.rank)
        .max(t.min_rank)
}

fn kind_name(k: nox_protocol::TaskKind) -> String {
    serde_json::to_value(k)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

/// One ladder step for a classified failure of `t` (state *before* the failure is applied).
/// `None` for failures that never count (INFRA, ENV, FLAKY): the reducer handles those.
///
/// The step's `change` is what the reducer applies and the runtime reads: `set_level` (R2, R5),
/// `edit_format` (R0), `context: "wide"` (R3), `model` + `min_rank` (R5).
pub fn for_task(
    t: &crate::state::TaskState,
    class: FailureClass,
    signature: &str,
    run_state: &crate::state::State,
) -> Option<(u8, u8, serde_json::Value)> {
    let cfg = &run_state.config;
    if matches!(
        class,
        FailureClass::Infra | FailureClass::Env | FailureClass::Flaky
    ) {
        return None;
    }
    let n = |c: &str| t.class_counts.get(c).copied().unwrap_or(0);
    let stronger = stronger_endpoint(t, cfg);
    let kind = kind_name(t.kind);
    let current_rank = current_rank(t, cfg);
    let max_attempts = cfg.max_attempts_per_task.max(1);
    let state = TaskLadderState {
        rung: t.rung,
        level: t.level,
        attempts_counted: t.attempts_counted,
        max_attempts_per_task: max_attempts,
        signature_history: t.signature_history.clone(),
        r0_used: n("EDIT_APPLY_FAILED") > 0,
        integration_failures: n("INTEGRATION_FAILURE"),
        boundary_violations: n("BOUNDARY_VIOLATION"),
        timeout_used_r1: n("TIMEOUT") > 0,
        oom_used_r1: n("OOM") > 0,
        // `T7.1.1` has been split twice: the id carries the depth
        split_depth: crate::split::depth_of(&t.id),
        replans_used: run_state.run.replans_used,
        current_model_rank: current_rank,
        max_model_rank: cfg
            .endpoints
            .values()
            .filter(|e| e.kinds.is_empty() || e.kinds.contains(&kind))
            .map(|e| e.rank)
            .max()
            .unwrap_or(0),
        edit_format: nox_protocol::EditFormat::WholeFile,
        ..Default::default()
    };
    let lcfg = LadderConfig {
        max_attempts_per_task: max_attempts,
        max_split_depth: cfg.max_split_depth,
        max_replans_per_run: cfg.max_replans_per_run,
        has_stronger_model: stronger.is_some(),
        // one replan is open at a time; the others wait or need a human
        no_replan: run_state.run.replan_open.is_some(),
        ..Default::default()
    };
    let card = TaskCard {
        id: t.id.clone(),
        title: String::new(),
        kind: t.kind,
        component: t.component.clone(),
        goal: String::new(),
        depends_on: vec![],
        conflicts_with: vec![],
        files_write: vec![],
        files_read: vec![],
        contracts: vec![],
        locks: vec![],
        steps: vec![],
        boundaries: vec![],
        hints: vec![],
        examples: vec![],
        pitfalls: vec![],
        checks: vec![],
        difficulty: t.difficulty,
        est_context_tokens: 0,
        subagent: None,
        skills: vec![],
    };
    let d = next(&state, class, signature, &card, &lcfg);
    // `next` skips R5 when nothing is stronger; if that ever disagrees, stop for a human
    let rung = if d.rung == Rung::R5 && stronger.is_none() {
        Rung::R7
    } else {
        d.rung
    };
    let mut change = serde_json::json!({
        "rung": format!("{rung:?}"),
        "add_previous_failure": rung != Rung::R7,
    });
    match (rung, stronger) {
        (Rung::R0, _) => change["edit_format"] = "whole_file".into(),
        (Rung::R2, _) => {
            change["set_level"] = (d.change.set_level.unwrap_or(t.level + 1).min(5)).into()
        }
        (Rung::R3, _) => change["context"] = "wide".into(),
        (Rung::R4, _) => change["split"] = true.into(),
        (Rung::R6, _) => change["replan"] = true.into(),
        (Rung::R5, Some((id, e))) => {
            change["model"] = id.into();
            change["min_rank"] = e.rank.into();
            if e.default_level > 0 {
                change["set_level"] = e.default_level.min(5).into();
            }
        }
        _ => {}
    }
    Some((t.rung, rung as u8, change))
}
