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

pub fn resolve(root: &Path, cfg: &Config) -> Resolved {
    if !cfg.subagents.enabled {
        return Resolved::default();
    }
    let (dir, mut warnings) = super::source::pinned_dir(root, cfg);
    let Some(dir) = dir else {
        return Resolved {
            warnings,
            ..Default::default()
        };
    };
    let catalog = Catalog::scan(&dir);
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
        catalog,
        by_kind,
        warnings,
    }
}
