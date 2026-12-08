//! How an agent and its skills reach one attempt.
//!
//! - Agent: a backend that selects agents natively (OpenCode) gets an agent file in the worktree
//!   and `NOX_SUBAGENT`; every other backend gets the charter at the top of the prompt.
//! - Skills: a backend with a skills directory (`skills_dir`, OpenCode default `.opencode/skills`,
//!   Claude-style `.claude/skills`) gets each skill directory copied there; every other backend gets
//!   the skill name and description in the prompt, plus the body while it fits `max_skills_tokens`.
//!
//! Installed files are `setup_files`: the worker writes them before the agent starts and removes
//! them (and any top-level directory they created) before committing.

use super::catalog::{Agent, Catalog, Skill};
use super::OPENCODE_AGENT_DIR;
use crate::backends::BackendSpec;
use std::fmt::Write;
use std::path::Path;

/// Placed before any agent text: X-agents charters open with a roll-call, a greeting and an
/// identity table meant for chat sessions.
pub const TASK_MODE: &str = "NOX task mode: you run non-interactively inside an automated pipeline. \
Skip any roll-call, greeting, persona introduction or identity table your instructions describe, and \
do not ask questions. Do the task below by editing files, then reply with one line saying what you \
changed.";

/// Rough token count (4 bytes per token), the same estimate the planner budget uses.
pub fn tokens(s: &str) -> usize {
    s.len().div_ceil(4)
}

/// What to put in the worktree, the environment and the prompt for one attempt.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Install {
    pub setup_files: Vec<(String, String)>,
    pub env: Vec<(String, String)>,
    /// text placed before the task (charter and/or skills); `None` → nothing
    pub preamble: Option<String>,
    /// skill ids used, in order
    pub skills: Vec<String>,
    /// declared skills the catalog does not have
    pub missing_skills: Vec<String>,
}

/// Every UTF-8 file under `dir`, as (path relative to `dir`, content), sorted.
fn files_of(dir: &Path) -> Vec<(String, String)> {
    fn walk(d: &Path, base: &Path, out: &mut Vec<(String, String)>) {
        let Ok(rd) = std::fs::read_dir(d) else {
            return;
        };
        let mut v: Vec<_> = rd.flatten().map(|e| e.path()).collect();
        v.sort();
        for p in v {
            if p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with('.'))
            {
                continue;
            }
            if p.is_dir() {
                walk(&p, base, out);
            } else if let Ok(text) = std::fs::read_to_string(&p) {
                let rel = p
                    .strip_prefix(base)
                    .unwrap_or(&p)
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((rel, text));
            }
        }
    }
    let mut out = vec![];
    walk(dir, dir, &mut out);
    out
}

/// Skills section for a prompt: names and descriptions always, bodies while within `budget` tokens.
pub fn skills_prompt(skills: &[&Skill], budget: usize) -> String {
    let mut s = String::from("## Skills\n\nApply these skills to the task.\n\n");
    let mut used = tokens(&s);
    for sk in skills {
        let head = format!("### {}\n\n{}\n\n", sk.id, sk.description.trim());
        used += tokens(&head);
        s.push_str(&head);
        let body = format!("{}\n\n", sk.body.trim());
        if !sk.body.trim().is_empty() && used + tokens(&body) <= budget {
            used += tokens(&body);
            s.push_str(&body);
        }
    }
    s.trim_end().to_string()
}

pub struct Options<'a> {
    pub skills: bool,
    pub max_skills_tokens: usize,
    /// skills the task asks for on top of the agent's own
    pub extra_skills: &'a [String],
}

pub fn plan(
    agent: Option<&Agent>,
    catalog: &Catalog,
    backend: &BackendSpec,
    opts: &Options,
) -> Install {
    let mut out = Install::default();
    let mut parts: Vec<String> = vec![];
    if let Some(a) = agent {
        if !a.native.is_empty() && a.native == backend.profile && a.mode != "subagent" {
            // the CLI already has this agent (user-level IDE directory): select it by name
            out.env.push(("NOX_SUBAGENT".to_string(), a.id.clone()));
        } else if backend.profile == "opencode" {
            out.setup_files.push((
                format!("{OPENCODE_AGENT_DIR}/{}.md", a.opencode_agent_name()),
                a.opencode_agent_file(),
            ));
            out.env
                .push(("NOX_SUBAGENT".to_string(), a.opencode_agent_name()));
        } else if !a.body.trim().is_empty() {
            parts.push(a.body.trim().to_string());
        }
    }
    if opts.skills {
        let mut wanted: Vec<&str> = agent
            .map(|a| a.skills.iter().map(String::as_str).collect())
            .unwrap_or_default();
        for s in opts.extra_skills {
            if !wanted.contains(&s.as_str()) {
                wanted.push(s);
            }
        }
        let mut found: Vec<&Skill> = vec![];
        for id in wanted {
            match catalog.skill(id) {
                Some(s) => found.push(s),
                None => out.missing_skills.push(id.to_string()),
            }
        }
        out.skills = found.iter().map(|s| s.id.clone()).collect();
        if !found.is_empty() {
            if backend.skills_dir.is_empty() {
                parts.push(skills_prompt(&found, opts.max_skills_tokens));
            } else {
                let dir = backend.skills_dir.trim_end_matches('/');
                for s in &found {
                    for (rel, text) in files_of(&s.dir) {
                        out.setup_files
                            .push((format!("{dir}/{}/{rel}", s.id), text));
                    }
                }
                let mut note = format!("## Skills\n\nInstalled for this task in `{dir}/`:\n\n");
                for s in &found {
                    let _ = writeln!(note, "- `{}`: {}", s.id, s.description.trim());
                }
                parts.push(note.trim_end().to_string());
            }
        }
    }
    if agent.is_some() {
        parts.insert(0, TASK_MODE.to_string());
    }
    if !parts.is_empty() {
        out.preamble = Some(parts.join("\n\n"));
    }
    out
}
