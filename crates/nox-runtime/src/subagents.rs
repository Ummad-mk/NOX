//! Subagent charters (`[subagents]`), e.g. <https://github.com/Ummad-mk/X-agents>: markdown files
//! `agents/<name>.md` with YAML frontmatter (`description`, `mode`, ...) and a role prompt body.
//!
//! `source` is a local directory or a git URL; a URL is cloned (and later pulled) into
//! `.nox/cache/x-agents` by `nox subagents --sync`, never implicitly during a run. Each task kind
//! maps to one charter. OpenCode backends get the charter as a project agent file in the attempt
//! worktree (`.opencode/agent/nox-<name>.md`, removed before the commit) and `--agent` via
//! `NOX_SUBAGENT`; every other backend gets the charter prepended to the task prompt.

use nox_protocol::TaskKind;
use nox_store::Config;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const CACHE_DIR: &str = ".nox/cache/x-agents";
pub const OPENCODE_AGENT_DIR: &str = ".opencode/agent";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Charter {
    pub name: String,
    pub description: String,
    pub body: String,
}

impl Charter {
    pub fn opencode_agent_name(&self) -> String {
        format!("nox-{}", self.name)
    }

    /// OpenCode agent file. The upstream frontmatter is replaced: `mode: subagent` cannot be
    /// selected with `opencode run --agent`, and unknown keys may fail OpenCode's config schema.
    pub fn opencode_agent_file(&self) -> String {
        let desc = self.description.replace('\n', " ");
        format!(
            "---\ndescription: {}\nmode: primary\n---\n\n{}\n",
            if desc.is_empty() { &self.name } else { &desc },
            self.body.trim()
        )
    }
}

fn is_remote(source: &str) -> bool {
    source.contains("://") || source.starts_with("git@")
}

/// Directory holding the charters, if configured and present.
pub fn dir(root: &Path, cfg: &Config) -> Option<PathBuf> {
    let s = cfg.subagents.source.trim();
    if !cfg.subagents.enabled || s.is_empty() {
        return None;
    }
    let d = if is_remote(s) {
        root.join(CACHE_DIR)
    } else {
        let p = Path::new(s);
        if p.is_absolute() {
            p.to_path_buf()
        } else {
            root.join(p)
        }
    };
    d.is_dir().then_some(d)
}

fn git(cwd: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// Clone or update a remote source into the cache. Returns a one-line description.
pub fn sync(root: &Path, cfg: &Config) -> Result<String, String> {
    let s = cfg.subagents.source.trim();
    if s.is_empty() {
        return Err("[subagents] source is empty".into());
    }
    if !is_remote(s) {
        return dir(root, cfg)
            .map(|d| format!("local {}", d.display()))
            .ok_or_else(|| format!("subagent directory `{s}` not found"));
    }
    let cache = root.join(CACHE_DIR);
    if cache.join(".git").is_dir() {
        git(&cache, &["fetch", "--depth", "1", "origin"])?;
        git(&cache, &["reset", "--hard", "FETCH_HEAD"])?;
    } else {
        let _ = std::fs::remove_dir_all(&cache);
        if let Some(p) = cache.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        let dest = cache.display().to_string();
        git(root, &["clone", "--depth", "1", s, &dest])?;
    }
    let head = git(&cache, &["rev-parse", "--short", "HEAD"]).unwrap_or_default();
    Ok(format!("{s} @ {head}"))
}

fn charter_path(dir: &Path, name: &str) -> Option<PathBuf> {
    [
        dir.join("agents").join(format!("{name}.md")),
        dir.join(format!("{name}.md")),
    ]
    .into_iter()
    .find(|p| p.is_file())
}

/// All charter names in the directory.
pub fn list(dir: &Path) -> Vec<String> {
    let base = if dir.join("agents").is_dir() {
        dir.join("agents")
    } else {
        dir.to_path_buf()
    };
    let mut v: Vec<String> = std::fs::read_dir(base)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            (p.extension().and_then(|x| x.to_str()) == Some("md"))
                .then(|| p.file_stem()?.to_str().map(str::to_string))
                .flatten()
        })
        .filter(|n| !n.eq_ignore_ascii_case("readme"))
        .collect();
    v.sort();
    v
}

pub fn parse(name: &str, text: &str) -> Charter {
    let mut description = String::new();
    let mut body = text;
    if let Some(rest) = text.strip_prefix("---") {
        if let Some(end) = rest.find("\n---") {
            for l in rest[..end].lines() {
                if let Some(d) = l.strip_prefix("description:") {
                    description = d.trim().trim_matches('"').trim_matches('\'').to_string();
                }
            }
            body = rest[end + 4..].trim_start_matches(['-', '\r', '\n']);
        }
    }
    Charter {
        name: name.to_string(),
        description,
        body: body.trim().to_string(),
    }
}

pub fn load(dir: &Path, name: &str) -> Option<Charter> {
    let text = std::fs::read_to_string(charter_path(dir, name)?).ok()?;
    Some(parse(name, &text))
}

/// Configured charter name for a task kind (stubs are implementation work).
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

pub const KINDS: [TaskKind; 6] = [
    TaskKind::Implement,
    TaskKind::Refactor,
    TaskKind::Test,
    TaskKind::Docs,
    TaskKind::Config,
    TaskKind::Stub,
];

/// Charter per kind; kinds whose charter is missing are left out.
pub fn resolve(root: &Path, cfg: &Config) -> Vec<(TaskKind, Charter)> {
    let Some(d) = dir(root, cfg) else {
        return vec![];
    };
    KINDS
        .iter()
        .filter_map(|k| {
            let n = name_for(cfg, *k);
            (!n.is_empty())
                .then(|| load(&d, n))
                .flatten()
                .map(|c| (*k, c))
        })
        .collect()
}

/// `nox subagents [--sync]`: optionally sync, then show the kind → charter mapping.
pub fn command(root: &Path, sync_first: bool) -> crate::planning::Report {
    use crate::exit::*;
    use crate::planning::{Line, Report};
    use serde_json::json;
    let cfg = match Config::load_project(root) {
        Ok(c) => c,
        Err(e) => return Report::error(EX_VALIDATION, "CONFIG", e.to_string()),
    };
    let mut lines = vec![];
    if sync_first {
        match sync(root, &cfg) {
            Ok(info) => lines.push(Line::new(
                json!({"type":"subagents_synced","source":info}),
                format!("synced {info}"),
            )),
            Err(e) => return Report::error(EX_TOOL_MISSING, "SUBAGENTS_SYNC", e),
        }
    }
    let Some(d) = dir(root, &cfg) else {
        let why = if !cfg.subagents.enabled {
            "disabled ([subagents] enabled = false)".to_string()
        } else if cfg.subagents.source.trim().is_empty() {
            "no [subagents] source configured".to_string()
        } else {
            format!(
                "`{}` not available; run `nox subagents --sync`",
                cfg.subagents.source
            )
        };
        lines.push(Line::new(
            json!({"type":"subagents","available":false,"reason":why}),
            format!("subagents: {why}"),
        ));
        return Report::new(EX_OK, lines);
    };
    let all = list(&d);
    for k in KINDS {
        let n = name_for(&cfg, k);
        let found = all.iter().any(|a| a == n);
        let kind = crate::backends::kind_str(k);
        lines.push(Line::new(
            json!({"type":"subagent","kind":kind,"charter":n,"found":found}),
            format!("{kind:<10} → {n}{}", if found { "" } else { "  (missing)" }),
        ));
    }
    lines.push(Line::new(
        json!({"type":"subagents","available":true,"dir":d.display().to_string(),"charters":all}),
        format!("{} charter(s) in {}", all.len(), d.display()),
    ));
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
            let all = list(&d);
            let missing: Vec<&str> = KINDS
                .iter()
                .map(|k| name_for(cfg, *k))
                .filter(|n| !n.is_empty() && !all.iter().any(|a| a == n))
                .collect();
            v.push((
                "subagents",
                if missing.is_empty() { "PASS" } else { "WARN" },
                format!(
                    "{} charter(s) in {}{}",
                    all.len(),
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
