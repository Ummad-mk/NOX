//! Coding-agent backends (`[[agents.backends]]`): how each attempt's adapter process is started and
//! which backend a ready task is routed to. A backend id doubles as the scheduler's endpoint key, so
//! `slots` bounds how many attempts run on it at once.

use nox_core::schedule;
use nox_core::state::{State, TaskState};
use nox_store::Config;
use std::path::PathBuf;

/// Profiles served by the bundled `nox-cli-agent` adapter.
pub const CLI_AGENT_PROFILES: &[&str] = &["opencode", "antigravity", "grok-build"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackendSpec {
    pub id: String,
    pub profile: String,
    pub argv: Vec<String>,
    pub env_allow: Vec<String>,
    pub model: String,
    pub slots: u32,
    pub timeout_s: u64,
    /// accepted task kinds (snake_case); empty → all
    pub kinds: Vec<String>,
}

/// `nox-cli-agent` next to the running binary, else `$NOX_CLI_AGENT`, else from `PATH`.
pub fn cli_agent_bin() -> String {
    if let Ok(p) = std::env::var("NOX_CLI_AGENT") {
        if !p.is_empty() {
            return p;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for dir in exe
            .parent()
            .into_iter()
            .chain(exe.parent().and_then(|d| d.parent()))
        {
            let cand: PathBuf = dir.join("nox-cli-agent");
            if cand.is_file() {
                return cand.display().to_string();
            }
        }
    }
    "nox-cli-agent".into()
}

/// Enabled backends in config order. No `[[agents.backends]]` → one backend `default` built from
/// `executor.adapter_cmd` (or `executor.adapter`) with `max_parallel_agents` slots.
pub fn resolve(cfg: &Config) -> Vec<BackendSpec> {
    let default_timeout = cfg.executor.default_timeout_s.max(1);
    if cfg.agents.backends.is_empty() {
        let argv = if cfg.executor.adapter_cmd.is_empty() {
            if CLI_AGENT_PROFILES.contains(&cfg.executor.adapter.as_str()) {
                vec![
                    cli_agent_bin(),
                    "--profile".into(),
                    cfg.executor.adapter.clone(),
                ]
            } else {
                vec![cfg.executor.adapter.clone()]
            }
        } else {
            cfg.executor.adapter_cmd.clone()
        };
        return vec![BackendSpec {
            id: "default".into(),
            profile: "custom".into(),
            argv,
            env_allow: vec![],
            model: String::new(),
            slots: cfg.parallel.max_parallel_agents.max(1),
            timeout_s: default_timeout,
            kinds: vec![],
        }];
    }
    cfg.agents
        .backends
        .iter()
        .filter(|b| b.enabled)
        .map(|b| {
            let argv = if b.command.is_empty() {
                let mut a = vec![cli_agent_bin(), "--profile".into(), b.profile.clone()];
                if !b.model.is_empty() {
                    a.push("--model".into());
                    a.push(b.model.clone());
                }
                a
            } else {
                b.command.clone()
            };
            BackendSpec {
                id: b.id.clone(),
                profile: b.profile.clone(),
                argv,
                env_allow: b.env.clone(),
                model: b.model.clone(),
                slots: b.slots.max(1),
                timeout_s: if b.timeout_s == 0 {
                    default_timeout
                } else {
                    b.timeout_s
                },
                kinds: b.kinds.clone(),
            }
        })
        .collect()
}

pub fn kind_str(k: nox_protocol::TaskKind) -> String {
    serde_json::to_value(k)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

/// Route a task: among enabled backends that accept its kind and are not excluded, the one with the
/// most free slots (ties → config order). `None` when no backend accepts the task at all.
pub fn select<'a>(
    backends: &'a [BackendSpec],
    state: &State,
    task: &TaskState,
    exclude: &[String],
) -> Option<&'a BackendSpec> {
    let kind = kind_str(task.kind);
    let eligible = backends
        .iter()
        .filter(|b| !exclude.contains(&b.id))
        .filter(|b| b.kinds.is_empty() || b.kinds.contains(&kind));
    let mut best: Option<(&BackendSpec, i64)> = None;
    for b in eligible {
        // ready tasks already routed here but not yet granted will compete for the same slots
        let routed = state
            .tasks
            .values()
            .filter(|t| {
                t.id != task.id
                    && !t.granted
                    && t.status == nox_protocol::TaskStatus::Ready
                    && t.model_id.as_deref() == Some(b.id.as_str())
            })
            .count() as i64;
        let free = b.slots as i64 - schedule::slots_in_use(state, &b.id) as i64 - routed;
        if best.map(|(_, f)| free > f).unwrap_or(true) {
            best = Some((b, free));
        }
    }
    best.map(|(b, _)| b)
}
