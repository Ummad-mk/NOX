//! Agents and skills already installed for the user's IDEs and agent CLIs.
//!
//! The directories are data (`[[subagents.ide]]`), so a new tool or a moved directory is a config
//! change. Built-in table, first match of an id wins:
//!
//! | name | agents | skills |
//! | --- | --- | --- |
//! | opencode | `.opencode/agent(s)`, `~/.config/opencode/agent(s)` | `.opencode/skills`, `~/.config/opencode/skills` |
//! | claude-code | `.claude/agents`, `~/.claude/agents` | `.claude/skills`, `~/.claude/skills` |
//! | cursor | `.cursor/agents`, `~/.cursor/agents` | |
//! | antigravity | `~/.gemini/config/plugins/*/agents` (UNVERIFIED) | `~/.gemini/config/plugins/*/skills` |
//! | grok-build | `.grok/agents`, `~/.grok/agents` (UNVERIFIED) | |

use super::catalog::Catalog;
use nox_store::{Config, IdeSource};
use std::path::{Path, PathBuf};

fn src(name: &str, agents: &[&str], skills: &[&str], profile: &str) -> IdeSource {
    IdeSource {
        name: name.into(),
        agents: agents.iter().map(|s| s.to_string()).collect(),
        skills: skills.iter().map(|s| s.to_string()).collect(),
        profile: profile.into(),
    }
}

pub fn default_sources() -> Vec<IdeSource> {
    vec![
        src(
            "opencode",
            &[
                ".opencode/agent",
                ".opencode/agents",
                "~/.config/opencode/agent",
                "~/.config/opencode/agents",
            ],
            &[
                ".opencode/skills",
                ".opencode/skill",
                "~/.config/opencode/skills",
                "~/.config/opencode/skill",
            ],
            "opencode",
        ),
        src(
            "claude-code",
            &[".claude/agents", "~/.claude/agents"],
            &[".claude/skills", "~/.claude/skills"],
            "",
        ),
        src("cursor", &[".cursor/agents", "~/.cursor/agents"], &[], ""),
        src(
            "antigravity",
            &["~/.gemini/config/plugins/*/agents"],
            &["~/.gemini/config/plugins/*/skills"],
            "",
        ),
        src("grok-build", &[".grok/agents", "~/.grok/agents"], &[], ""),
    ]
}

pub fn sources(cfg: &Config) -> Vec<IdeSource> {
    if cfg.subagents.ide.is_empty() {
        default_sources()
    } else {
        cfg.subagents.ide.clone()
    }
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

/// Existing directories for one pattern, and whether they are user-level (outside the project).
pub fn expand(root: &Path, pattern: &str) -> Vec<(PathBuf, bool)> {
    let (base, rest, user) = if let Some(r) = pattern.strip_prefix("~/") {
        match home() {
            Some(h) => (h, r, true),
            None => return vec![],
        }
    } else if Path::new(pattern).is_absolute() {
        (PathBuf::from("/"), pattern.trim_start_matches('/'), true)
    } else {
        (root.to_path_buf(), pattern, false)
    };
    let mut cur = vec![base];
    for seg in rest.split('/').filter(|s| !s.is_empty()) {
        let mut next = vec![];
        for d in &cur {
            if seg == "*" {
                let mut subs: Vec<PathBuf> = std::fs::read_dir(d)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_dir())
                    .collect();
                subs.sort();
                next.extend(subs);
            } else {
                next.push(d.join(seg));
            }
        }
        cur = next;
    }
    cur.into_iter()
        .filter(|p| p.is_dir())
        .map(|p| (p, user))
        .collect()
}

/// Every agent and skill the IDE table finds. Project directories come first within a source, so
/// a project agent shadows a user-level one with the same id.
pub fn scan(root: &Path, cfg: &Config) -> (Catalog, Vec<String>) {
    let mut c = Catalog {
        root: root.to_path_buf(),
        ..Default::default()
    };
    let mut searched = vec![];
    for s in sources(cfg) {
        let mut dirs: Vec<(PathBuf, bool)> =
            s.agents.iter().flat_map(|p| expand(root, p)).collect();
        dirs.sort_by_key(|(_, user)| *user);
        for (d, user) in dirs {
            let before = c.agents.len();
            c.add_agents(&d, &d, true, &s.name);
            for a in &mut c.agents[before..] {
                a.path = d.join(&a.path).display().to_string();
                if user {
                    a.native = s.profile.clone();
                }
            }
            searched.push(d.display().to_string());
        }
        for p in &s.skills {
            for (d, _) in expand(root, p) {
                c.add_skills(&d, &d);
            }
        }
    }
    (c, searched)
}
