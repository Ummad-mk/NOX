//! Which agent a task gets. A missing agent is a warning, never a failed run.

use super::catalog::{Agent, Catalog};
use nox_protocol::{TaskCard, TaskKind};
use nox_store::Config;
use std::path::Path;

pub const KINDS: [TaskKind; 6] = [
    TaskKind::Implement,
    TaskKind::Refactor,
    TaskKind::Test,
    TaskKind::Docs,
    TaskKind::Config,
    TaskKind::Stub,
];

/// Configured agent id for a task kind (stubs are implementation work).
pub fn name_for(cfg: &Config, kind: TaskKind) -> &str {
    let s = &cfg.subagents;
    match kind {
        TaskKind::Implement | TaskKind::Stub => &s.implement,
        TaskKind::Refactor => &s.refactor,
        TaskKind::Test => &s.test,
        TaskKind::Docs => &s.docs,
        TaskKind::Config => &s.config,
    }
}

/// The agents available to a run and how tasks map onto them.
#[derive(Clone, Debug, Default)]
pub struct Resolved {
    /// `[subagents] provider` after `.nox/settings.toml` and `--subagents`
    pub configured: String,
    /// where the agents actually come from: `x-agents`, `ide` or `off`
    pub provider: String,
    pub catalog: Catalog,
    pub by_kind: Vec<(TaskKind, Agent)>,
    pub warnings: Vec<String>,
}

impl Resolved {
    pub fn for_task(&self, card: &TaskCard) -> Option<&Agent> {
        self.by_kind
            .iter()
            .find(|(k, _)| *k == card.kind)
            .map(|(_, a)| a)
    }

    pub fn is_empty(&self) -> bool {
        self.by_kind.is_empty()
    }
}

fn off(configured: &str, warnings: Vec<String>) -> Resolved {
    Resolved {
        configured: configured.to_string(),
        provider: "off".into(),
        warnings,
        ..Default::default()
    }
}

/// The catalog the provider selects, with warnings. `auto` uses IDE agents when any are found.
pub fn catalog(root: &Path, cfg: &Config) -> (String, Option<Catalog>, Vec<String>) {
    let configured = cfg.subagents.provider.as_str();
    if !cfg.subagents.enabled || configured == "off" {
        return ("off".into(), None, vec![]);
    }
    if configured != "x-agents" {
        let (c, searched) = super::ide::scan(root, cfg);
        if !c.agents.is_empty() {
            return ("ide".into(), Some(c), vec![]);
        }
        if configured == "ide" {
            let w = format!(
                "provider `ide`: no agents found (searched {})",
                if searched.is_empty() {
                    "no existing directory".to_string()
                } else {
                    searched.join(", ")
                }
            );
            return ("ide".into(), None, vec![w]);
        }
    }
    let (dir, warnings) = super::source::pinned_dir(root, cfg);
    ("x-agents".into(), dir.map(|d| Catalog::scan(&d)), warnings)
}

pub fn resolve(root: &Path, cfg: &Config) -> Resolved {
    let configured = cfg.subagents.provider.clone();
    let (provider, catalog, mut warnings) = catalog(root, cfg);
    let Some(catalog) = catalog else {
        let mut r = off(&configured, warnings);
        if provider != "off" {
            r.provider = provider;
        }
        return r;
    };
    let mut by_kind = vec![];
    for k in KINDS {
        let n = name_for(cfg, k);
        if n.is_empty() {
            continue;
        }
        match catalog.agent(n) {
            Some(a) => by_kind.push((k, a.clone())),
            None => {
                let w = format!(
                    "agent `{n}` (for {} tasks) is not in the catalog",
                    crate::backends::kind_str(k)
                );
                if !warnings.contains(&w) {
                    warnings.push(w);
                }
            }
        }
    }
    Resolved {
        configured,
        provider,
        catalog,
        by_kind,
        warnings,
    }
}
