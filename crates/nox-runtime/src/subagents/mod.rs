//! Subagents (`[subagents]`): role charters such as <https://github.com/Ummad-mk/X-agents>, given to
//! the coding agent of each task.
//!
//! - `catalog`: agents, skills and commands read generically from a source directory;
//! - `source`: local directory or git URL, `nox subagents --sync`, the pinning lock;
//! - `ide`: agents and skills already installed for the user's IDEs (`provider = "ide"`);
//! - `resolve`: the provider switch and which agent a task gets;
//! - `install`: how an agent and its skills reach one attempt.
//!
//! OpenCode backends get the agent as a project agent file in the attempt worktree
//! (`.opencode/agent/nox-<id>.md`, removed before the commit) selected with `--agent` via
//! `NOX_SUBAGENT`; every other backend gets the charter prepended to the task prompt.

pub mod catalog;
pub mod ide;
pub mod install;
pub mod resolve;
pub mod source;

pub use catalog::{Agent, Catalog, CommandDef, Diff, Skill};
pub use resolve::{name_for, resolve, Pick, Resolved, KINDS};
pub use source::{dir, read_lock, sync, Lock, CACHE_DIR, LOCK_FILE};

use crate::exit::*;
use crate::planning::{Line, Report};
use nox_store::Config;
use serde_json::json;
use std::path::Path;

pub const OPENCODE_AGENT_DIR: &str = ".opencode/agent";

/// Parse one charter (`id` is the file stem).
pub fn parse(id: &str, text: &str) -> Agent {
    catalog::parse_agent(id, text)
}

/// What `nox subagents` should do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// kind → agent mapping (after an optional sync)
    Status { sync: bool },
    /// every agent, skill and command
    List,
    /// one entry in full
    Show(String),
    /// set the provider in `.nox/settings.toml`
    Use(String),
}

fn short(s: &str) -> &str {
    &s[..s.len().min(12)]
}

fn one_line(s: &str, n: usize) -> String {
    let l = s.lines().next().unwrap_or("").trim();
    if l.chars().count() <= n {
        l.to_string()
    } else {
        format!("{}…", l.chars().take(n).collect::<String>())
    }
}

/// `nox subagents [--sync] [list | show <id>]`.
pub fn command(root: &Path, action: Action) -> Report {
    let cfg = match Config::load_project(root) {
        Ok(c) => c,
        Err(e) => return Report::error(EX_VALIDATION, "CONFIG", e.to_string()),
    };
    let mut lines = vec![];
    if let Action::Use(p) = &action {
        if !nox_store::SUBAGENT_PROVIDERS.contains(&p.as_str()) {
            return Report::error(
                EX_USAGE,
                "PROVIDER",
                format!("unknown provider `{p}`; use one of x-agents, ide, auto, off"),
            );
        }
        let cfg = match Config::save_setting(root, "subagents", "provider", p) {
            Ok(c) => c,
            Err(e) => return Report::error(EX_VALIDATION, "CONFIG", e.to_string()),
        };
        let r = resolve(root, &cfg);
        lines.push(Line::new(
            json!({"type":"subagents_provider","configured":r.configured,"provider":r.provider,
                   "agents":r.catalog.agents.len(),"file":Config::SETTINGS_FILE}),
            format!(
                "subagents provider = {p} (saved in {}); agents now come from {} ({} found)",
                Config::SETTINGS_FILE,
                r.provider,
                r.catalog.agents.len()
            ),
        ));
        return Report::new(EX_OK, lines);
    }
    if let Action::Status { sync: true } = action {
        match sync(root, &cfg) {
            Ok(s) => {
                let d = &s.diff;
                lines.push(Line::new(
                    json!({"type":"subagents_synced","source":s.lock.source,"ref":s.lock.git_ref,
                           "commit":s.lock.commit,"catalog_hash":s.lock.catalog_hash,
                           "agents":s.lock.agents,"skills":s.lock.skills,"commands":s.lock.commands,
                           "added":d.added,"removed":d.removed,"changed":d.changed}),
                    format!(
                        "synced {}{} @ {}: {} agents, {} skills, {} commands",
                        s.lock.source,
                        if s.lock.git_ref.is_empty() {
                            String::new()
                        } else {
                            format!(" ({})", s.lock.git_ref)
                        },
                        if s.lock.commit.is_empty() {
                            "local"
                        } else {
                            short(&s.lock.commit)
                        },
                        s.lock.agents,
                        s.lock.skills,
                        s.lock.commands
                    ),
                ));
                for (what, list) in [
                    ("added", &d.added),
                    ("removed", &d.removed),
                    ("changed", &d.changed),
                ] {
                    if !list.is_empty() {
                        lines.push(Line::new(
                            json!({"type":"subagents_diff","what":what,"entries":list}),
                            format!("  {what}: {}", list.join(", ")),
                        ));
                    }
                }
            }
            Err(e) => return Report::error(EX_TOOL_MISSING, "SUBAGENTS_SYNC", e),
        }
    }
    let r = resolve(root, &cfg);
    for w in &r.warnings {
        lines.push(Line::new(
            json!({"type":"subagents_warning","message":w}),
            format!("warning: {w}"),
        ));
    }
    if r.catalog.root.as_os_str().is_empty() {
        let why = if !cfg.subagents.enabled {
            "disabled ([subagents] enabled = false)".to_string()
        } else if r.provider == "off" {
            "off ([subagents] provider = \"off\")".to_string()
        } else if r.provider == "ide" {
            "provider `ide`: no IDE agents found".to_string()
        } else if cfg.subagents.source.trim().is_empty() {
            "no [subagents] source configured".to_string()
        } else {
            format!(
                "`{}` not available; run `nox subagents --sync`",
                cfg.subagents.source
            )
        };
        lines.push(Line::new(
            json!({"type":"subagents","available":false,"reason":why,
                   "configured":r.configured,"provider":r.provider}),
            format!("subagents: {why}"),
        ));
        return Report::new(
            if matches!(action, Action::Show(_)) {
                EX_USAGE
            } else {
                EX_OK
            },
            lines,
        );
    }
    let c = &r.catalog;
    match action {
        Action::Status { .. } => {
            for k in KINDS {
                let n = name_for(&cfg, k);
                let found = c.agent(n).is_some();
                let kind = crate::backends::kind_str(k);
                lines.push(Line::new(
                    json!({"type":"subagent","kind":kind,"charter":n,"found":found}),
                    format!("{kind:<10} → {n}{}", if found { "" } else { "  (missing)" }),
                ));
            }
            let lock = read_lock(root);
            let all: Vec<&str> = c.agents.iter().map(|a| a.id.as_str()).collect();
            lines.push(Line::new(
                json!({"type":"subagents","available":true,"dir":c.root.display().to_string(),
                       "configured":r.configured,"provider":r.provider,
                       "charters":all,"skills":c.skills.len(),"commands":c.commands.len(),
                       "commit":lock.as_ref().map(|l| l.commit.clone())}),
                format!(
                    "provider {}{}: {} agents, {} skills, {} commands in {}{}",
                    r.provider,
                    if r.configured != r.provider {
                        format!(" ({})", r.configured)
                    } else {
                        String::new()
                    },
                    c.agents.len(),
                    c.skills.len(),
                    c.commands.len(),
                    c.root.display(),
                    lock.filter(|l| !l.commit.is_empty() && r.provider == "x-agents")
                        .map(|l| format!(" @ {}", short(&l.commit)))
                        .unwrap_or_default()
                ),
            ));
        }
        Action::List => {
            for a in &c.agents {
                lines.push(Line::new(
                    json!({"type":"agent","id":a.id,"description":a.description,"skills":a.skills,
                           "path":a.path,"origin":a.origin}),
                    format!("agent    {:<24} {}", a.id, one_line(&a.description, 90)),
                ));
            }
            for s in &c.skills {
                lines.push(Line::new(
                    json!({"type":"skill","id":s.id,"description":s.description,"path":s.path}),
                    format!("skill    {:<24} {}", s.id, one_line(&s.description, 90)),
                ));
            }
            for m in &c.commands {
                lines.push(Line::new(
                    json!({"type":"command","id":m.id,"description":m.description,"agent":m.agent,"path":m.path}),
                    format!("command  {:<24} {}", m.id, one_line(&m.description, 90)),
                ));
            }
        }
        Action::Show(id) => {
            if let Some(a) = c.agent(&id) {
                lines.push(Line::new(
                    json!({"type":"agent","id":a.id,"description":a.description,"mode":a.mode,
                           "skills":a.skills,"extra":a.extra,"path":a.path,"body":a.body}),
                    format!(
                        "agent {} ({})\n{}\nskills: {}\n\n{}",
                        a.id,
                        a.path,
                        a.description,
                        a.skills.join(", "),
                        a.body
                    ),
                ));
            } else if let Some(s) = c.skill(&id) {
                lines.push(Line::new(
                    json!({"type":"skill","id":s.id,"description":s.description,"path":s.path,"body":s.body}),
                    format!("skill {} ({})\n{}\n\n{}", s.id, s.path, s.description, s.body),
                ));
            } else if let Some(m) = c.command(&id) {
                lines.push(Line::new(
                    json!({"type":"command","id":m.id,"description":m.description,"agent":m.agent,"path":m.path,"body":m.body}),
                    format!("command {} ({})\n{}\n\n{}", m.id, m.path, m.description, m.body),
                ));
            } else {
                return Report::error(
                    EX_USAGE,
                    "NOT_FOUND",
                    format!("no agent, skill or command `{id}`"),
                );
            }
        }
        Action::Use(_) => {}
    }
    Report::new(EX_OK, lines)
}

/// Doctor rows: (name, PASS/WARN, detail) for backends and subagent charters.
pub fn diagnose(root: &Path, cfg: &Config) -> Vec<(&'static str, &'static str, String)> {
    let mut v = vec![];
    for b in crate::backends::resolve(cfg) {
        let adapter_ok = crate::backends::on_path(&b.argv[0]);
        v.push((
            "backend",
            if adapter_ok { "PASS" } else { "WARN" },
            format!(
                "{} profile={} slots={} adapter={}{}",
                b.id,
                b.profile,
                b.slots,
                b.argv[0],
                if adapter_ok { "" } else { " (not found)" }
            ),
        ));
        if let Some(bin) = crate::backends::agent_binary(&b.profile) {
            let ok = crate::backends::on_path(&bin);
            v.push((
                "agent_cli",
                if ok { "PASS" } else { "WARN" },
                format!(
                    "{} needs `{bin}`{}",
                    b.id,
                    if ok { "" } else { " (not on PATH)" }
                ),
            ));
        }
    }
    let (provider, ide_catalog, _) = if cfg.subagents.provider == "x-agents" {
        ("x-agents".to_string(), None, vec![])
    } else {
        resolve::catalog(root, cfg)
    };
    v.push((
        "subagents_provider",
        "PASS",
        format!("configured {} → {provider}", cfg.subagents.provider),
    ));
    if provider == "off" {
        return v;
    }
    if provider == "ide" {
        let n = ide_catalog.as_ref().map_or(0, |c| c.agents.len());
        v.push((
            "subagents",
            if n > 0 { "PASS" } else { "WARN" },
            format!("{n} IDE agent(s) found"),
        ));
        return v;
    }
    match dir(root, cfg) {
        None if cfg.subagents.enabled && !cfg.subagents.source.trim().is_empty() => v.push((
            "subagents",
            "WARN",
            format!(
                "{} not synced; run `nox subagents --sync`",
                cfg.subagents.source
            ),
        )),
        None => v.push(("subagents", "PASS", "none configured".into())),
        Some(d) => {
            let c = Catalog::scan(&d);
            let missing: Vec<&str> = KINDS
                .iter()
                .map(|k| name_for(cfg, *k))
                .filter(|n| !n.is_empty() && c.agent(n).is_none())
                .fold(vec![], |mut acc, n| {
                    if !acc.contains(&n) {
                        acc.push(n);
                    }
                    acc
                });
            v.push((
                "subagents",
                if missing.is_empty() { "PASS" } else { "WARN" },
                format!(
                    "{} charter(s), {} skill(s) in {}{}",
                    c.agents.len(),
                    c.skills.len(),
                    d.display(),
                    if missing.is_empty() {
                        String::new()
                    } else {
                        format!("; missing: {}", missing.join(", "))
                    }
                ),
            ));
        }
    }
    v
}
