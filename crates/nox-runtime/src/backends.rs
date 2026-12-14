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
    /// worktree directory for skills; empty → skills go into the prompt
    pub skills_dir: String,
    /// resource profile for the scheduler's ledger
    pub resources: nox_core::state::EndpointCfg,
}

fn default_skills_dir(profile: &str) -> String {
    match profile {
        "opencode" => ".opencode/skills".into(),
        _ => String::new(),
    }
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
        let profile = if cfg.executor.adapter_cmd.is_empty()
            && CLI_AGENT_PROFILES.contains(&cfg.executor.adapter.as_str())
        {
            cfg.executor.adapter.clone()
        } else {
            "custom".into()
        };
        return vec![BackendSpec {
            id: "default".into(),
            skills_dir: default_skills_dir(&profile),
            resources: Default::default(),
            profile,
            argv,
            env_allow: profile_env(&cfg.executor.adapter),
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
                env_allow: profile_env(&b.profile)
                    .into_iter()
                    .chain(b.env.iter().cloned())
                    .collect(),
                model: b.model.clone(),
                slots: b.slots.max(1),
                timeout_s: if b.timeout_s == 0 {
                    default_timeout
                } else {
                    b.timeout_s
                },
                kinds: b.kinds.clone(),
                skills_dir: b
                    .skills_dir
                    .clone()
                    .unwrap_or_else(|| default_skills_dir(&b.profile)),
                resources: nox_core::state::EndpointCfg {
                    kind: if b.kind == "local" {
                        nox_core::state::EndpointKind::Local
                    } else {
                        nox_core::state::EndpointKind::Cloud
                    },
                    context_window_tokens: b.context_window_tokens,
                    ram_per_1k_ctx_mb: b.ram_per_1k_ctx_mb,
                    ram_base_mb: b.ram_base_mb,
                    rpm_limit: b.rpm_limit,
                    tpm_limit: b.tpm_limit,
                    daily_request_cap: b.daily_request_cap,
                    rank: b.rank,
                    default_level: b.default_level,
                    kinds: b.kinds.clone(),
                },
            }
        })
        .collect()
}

/// Agent CLI a bundled profile drives (same overrides as `nox-cli-agent`).
pub fn agent_binary(profile: &str) -> Option<String> {
    let (var, default) = match profile {
        "opencode" => ("NOX_OPENCODE_BIN", "opencode"),
        "antigravity" => ("NOX_ANTIGRAVITY_BIN", "antigravity"),
        "grok-build" => ("NOX_GROK_BIN", "grok"),
        _ => return None,
    };
    Some(std::env::var(var).unwrap_or_else(|_| default.to_string()))
}

/// Environment a bundled profile always needs: the agent binary override and the agent CLI's own
/// config/credential locations.
fn profile_env(profile: &str) -> Vec<String> {
    let bin = match profile {
        "opencode" => "NOX_OPENCODE_BIN",
        "antigravity" => "NOX_ANTIGRAVITY_BIN",
        "grok-build" => "NOX_GROK_BIN",
        _ => return vec![],
    };
    [
        bin,
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_CACHE_HOME",
        "XDG_STATE_HOME",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

/// A path that exists, or a program name found on `PATH`.
pub fn on_path(program: &str) -> bool {
    // Windows runs `name.exe`, `name.cmd`, ... for a bare `name` (PATHEXT)
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".EXE;.CMD;.BAT".into())
            .split(';')
            .filter(|e| !e.is_empty())
            .map(str::to_string)
            .collect()
    } else {
        Vec::new()
    };
    let found = |base: &std::path::Path| {
        base.is_file()
            || exts.iter().any(|e| {
                let mut s = base.as_os_str().to_owned();
                s.push(e);
                std::path::Path::new(&s).is_file()
            })
    };
    let p = std::path::Path::new(program);
    if p.components().count() > 1 {
        return found(p);
    }
    std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).any(|d| found(&d.join(program))))
        .unwrap_or(false)
}

pub fn kind_str(k: nox_protocol::TaskKind) -> String {
    serde_json::to_value(k)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

/// Route a task: among enabled backends that accept its kind and are not excluded, the one with the
/// most free slots (ties → config order). `None` when no backend accepts the task at all.
/// Route a task: among the backends that accept its kind (and are not excluded), the one with the
/// most free slots, preferring backends that are not held for long (open circuit, daily cap).
pub fn select<'a>(
    backends: &'a [BackendSpec],
    state: &State,
    task: &TaskState,
    exclude: &[String],
    now_ms: i64,
) -> Option<&'a BackendSpec> {
    let eligible = eligible(backends, task, exclude);
    let up: Vec<&BackendSpec> = eligible
        .iter()
        .copied()
        .filter(|b| {
            !nox_core::capacity::hold(state, &b.id, now_ms, 0)
                .map(|h| h.reroute_now())
                .unwrap_or(false)
        })
        .collect();
    most_free(if up.is_empty() { &eligible } else { &up }, state, task).map(|(b, _)| b)
}

/// A better backend for a task whose backend is saturated or held: one that can take it now
/// (free slot, no hold). `None` keeps the current routing.
pub fn reroute<'a>(
    backends: &'a [BackendSpec],
    state: &State,
    task: &TaskState,
    exclude: &[String],
    now_ms: i64,
) -> Option<&'a BackendSpec> {
    let open: Vec<&BackendSpec> = eligible(backends, task, exclude)
        .into_iter()
        .filter(|b| nox_core::capacity::hold(state, &b.id, now_ms, 0).is_none())
        .collect();
    most_free(&open, state, task)
        .filter(|(_, free)| *free > 0)
        .map(|(b, _)| b)
}

fn eligible<'a>(
    backends: &'a [BackendSpec],
    task: &TaskState,
    exclude: &[String],
) -> Vec<&'a BackendSpec> {
    let kind = kind_str(task.kind);
    backends
        .iter()
        .filter(|b| !exclude.contains(&b.id))
        .filter(|b| b.kinds.is_empty() || b.kinds.contains(&kind))
        .filter(|b| b.resources.rank >= task.min_rank)
        .collect()
}

/// The backend with the most free slots (the first on ties) and that number.
fn most_free<'a>(
    candidates: &[&'a BackendSpec],
    state: &State,
    task: &TaskState,
) -> Option<(&'a BackendSpec, i64)> {
    let mut best: Option<(&BackendSpec, i64)> = None;
    for b in candidates.iter().copied() {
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
    best
}
