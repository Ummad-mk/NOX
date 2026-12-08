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

/// Why a task got its agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// the plan named it (`TaskCard.subagent`)
    Planner,
    /// `[subagents]` kind mapping
    Config,
    /// best match of the task text against agent descriptions and duties
    Matched,
}

const STOP: [&str; 24] = [
    "the", "and", "for", "with", "that", "this", "from", "into", "you", "your", "are", "all",
    "any", "use", "add", "new", "task", "code", "make", "file", "files", "each", "only", "when",
];

fn words(s: &str) -> std::collections::BTreeSet<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|w| w.len() >= 3 && !STOP.contains(&w.as_str()))
        .map(|w| {
            if w.len() > 4 && w.ends_with("ies") {
                format!("{}y", &w[..w.len() - 3])
            } else if w.len() > 3 && w.ends_with('s') && !w.ends_with("ss") {
                w[..w.len() - 1].to_string()
            } else {
                w
            }
        })
        .collect()
}

/// Overlap of the task's words with the agent's id, description and duties (id words count 3x).
pub fn score(card: &TaskCard, agent: &Agent) -> usize {
    let task = words(&format!(
        "{} {} {} {} {}",
        crate::backends::kind_str(card.kind),
        card.title,
        card.goal,
        card.component,
        card.steps.join(" ")
    ));
    let id = words(&agent.id.replace('-', " "));
    let text = words(&format!("{} {}", agent.description, agent.duties()));
    task.iter()
        .map(|w| {
            if id.contains(w) {
                3
            } else if text.contains(w) {
                1
            } else {
                0
            }
        })
        .sum()
}

/// A scored match needs at least this much overlap.
pub const MIN_SCORE: usize = 3;

impl Resolved {
    /// `card.subagent` > `[subagents]` kind map > scored match > none.
    pub fn pick(&self, card: &TaskCard) -> Option<(&Agent, Pick)> {
        if let Some(a) = card
            .subagent
            .as_deref()
            .and_then(|id| self.catalog.agent(id))
        {
            return Some((a, Pick::Planner));
        }
        if let Some((_, a)) = self.by_kind.iter().find(|(k, _)| *k == card.kind) {
            return Some((a, Pick::Config));
        }
        let mut best: Option<(&Agent, usize)> = None;
        for a in &self.catalog.agents {
            let s = score(card, a);
            if s >= MIN_SCORE && best.is_none_or(|(_, b)| s > b) {
                best = Some((a, s));
            }
        }
        best.map(|(a, _)| (a, Pick::Matched))
    }

    pub fn for_task(&self, card: &TaskCard) -> Option<&Agent> {
        self.pick(card).map(|(a, _)| a)
    }

    pub fn is_empty(&self) -> bool {
        self.by_kind.is_empty()
    }

    /// Catalog summary for the decompose prompt; `None` without agents.
    pub fn planner_block(&self, max_skills: usize) -> Option<String> {
        use std::fmt::Write;
        if self.catalog.agents.is_empty() {
            return None;
        }
        let cut = |s: &str, n: usize| {
            let l = s.lines().next().unwrap_or("").trim();
            if l.chars().count() <= n {
                l.to_string()
            } else {
                format!("{}…", l.chars().take(n).collect::<String>())
            }
        };
        let mut s = String::from(
            "<agents>\nOptional per task: `\"subagent\": \"<agent id>\"` to choose the agent that does it, and \
             `\"skills\": [\"<skill id>\", …]` for skills beyond the agent's own. Use only ids listed here; \
             omit both to let NOX choose.\n\nagents:\n",
        );
        for a in &self.catalog.agents {
            let _ = writeln!(s, "- {}: {}", a.id, cut(&a.description, 120));
        }
        if !self.catalog.skills.is_empty() {
            s.push_str("\nskills:\n");
            for k in self.catalog.skills.iter().take(max_skills) {
                let _ = writeln!(s, "- {}: {}", k.id, cut(&k.description, 70));
            }
            if self.catalog.skills.len() > max_skills {
                let _ = writeln!(s, "- … {} more", self.catalog.skills.len() - max_skills);
            }
        }
        s.push_str("</agents>\n");
        Some(s)
    }

    /// Plan lint: subagents and skills the catalog does not have (each a warning; the task falls
    /// back to NOX's own choice).
    pub fn lint(&self, tasks: &[TaskCard]) -> Vec<(String, String, String)> {
        let mut out = vec![];
        if self.provider == "off" {
            return out;
        }
        for (i, t) in tasks.iter().enumerate() {
            if let Some(a) = &t.subagent {
                if self.catalog.agent(a).is_none() {
                    out.push((
                        "SUBAGENT_UNKNOWN".into(),
                        format!("tasks[{i}].subagent"),
                        format!("{}: agent `{a}` is not in the catalog; NOX picks one", t.id),
                    ));
                }
            }
            for k in &t.skills {
                if self.catalog.skill(k).is_none() {
                    out.push((
                        "SKILL_UNKNOWN".into(),
                        format!("tasks[{i}].skills"),
                        format!("{}: skill `{k}` is not in the catalog; ignored", t.id),
                    ));
                }
            }
        }
        out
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
