//! Where X-agents style charters come from, and pinning.
//!
//! `[subagents] source` is a local directory or a git URL. A URL is fetched into
//! `.nox/cache/x-agents` only by `nox subagents --sync` (optionally at `[subagents] ref`: a branch,
//! tag or commit). The sync writes `.nox/subagents.lock` (source, ref, commit, catalog hash); a run
//! checks the cache out at the locked commit (offline), so every run of a project sees the same
//! charters until the next explicit sync.

use super::catalog::{Catalog, Diff};
use nox_store::Config;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const CACHE_DIR: &str = ".nox/cache/x-agents";
pub const LOCK_FILE: &str = ".nox/subagents.lock";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lock {
    pub source: String,
    #[serde(rename = "ref")]
    pub git_ref: String,
    /// commit of the source (empty for a local directory that is not a git checkout)
    pub commit: String,
    pub catalog_hash: String,
    pub agents: usize,
    pub skills: usize,
    pub commands: usize,
    /// `kind:id → hash` at the sync, so the next sync can report what changed
    #[serde(default)]
    pub entries: BTreeMap<String, String>,
}

pub fn is_remote(source: &str) -> bool {
    source.contains("://") || source.starts_with("git@")
}

fn configured(cfg: &Config) -> Option<&str> {
    let s = cfg.subagents.source.trim();
    (!s.is_empty()).then_some(s)
}

/// Directory of the X-agents source, if configured and present (no checkout, no network).
pub fn dir(root: &Path, cfg: &Config) -> Option<PathBuf> {
    let s = configured(cfg)?;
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

pub(crate) fn git(cwd: &Path, args: &[&str]) -> Result<String, String> {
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

pub fn read_lock(root: &Path) -> Option<Lock> {
    let text = std::fs::read_to_string(root.join(LOCK_FILE)).ok()?;
    serde_json::from_str(&text).ok()
}

fn write_lock(root: &Path, lock: &Lock) -> Result<(), String> {
    let text = serde_json::to_string_pretty(lock).map_err(|e| e.to_string())?;
    crate::atomic_write(root.join(LOCK_FILE), text.as_bytes()).map_err(|e| e.to_string())
}

/// Result of `nox subagents --sync`.
#[derive(Clone, Debug)]
pub struct Synced {
    pub lock: Lock,
    pub diff: Diff,
}

/// Fetch (remote) or re-read (local) the source, record the lock, report what changed.
pub fn sync(root: &Path, cfg: &Config) -> Result<Synced, String> {
    let s = configured(cfg).ok_or("[subagents] source is empty")?;
    let git_ref = cfg.subagents.git_ref.trim();
    let before = read_lock(root)
        .filter(|l| l.source == s)
        .map(|l| l.entries)
        .unwrap_or_default();
    let (d, commit) = if is_remote(s) {
        let cache = root.join(CACHE_DIR);
        if !cache.join(".git").is_dir() {
            let _ = std::fs::remove_dir_all(&cache);
            std::fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
            git(&cache, &["init", "-q"])?;
            git(&cache, &["remote", "add", "origin", s])?;
        } else {
            git(&cache, &["remote", "set-url", "origin", s])?;
        }
        let want = if git_ref.is_empty() { "HEAD" } else { git_ref };
        git(&cache, &["fetch", "-q", "--depth", "1", "origin", want])?;
        git(
            &cache,
            &["checkout", "-q", "--detach", "--force", "FETCH_HEAD"],
        )?;
        let _ = git(&cache, &["clean", "-q", "-fdx"]);
        let commit = git(&cache, &["rev-parse", "HEAD"])?;
        (cache, commit)
    } else {
        let d = dir(root, cfg).ok_or_else(|| format!("subagent directory `{s}` not found"))?;
        let commit = git(&d, &["rev-parse", "HEAD"]).unwrap_or_default();
        (d, commit)
    };
    let after = Catalog::scan(&d);
    if after.agents.is_empty() {
        return Err(format!("no agent charters found in {}", d.display()));
    }
    let lock = Lock {
        source: s.to_string(),
        git_ref: git_ref.to_string(),
        commit,
        catalog_hash: after.hash(),
        agents: after.agents.len(),
        skills: after.skills.len(),
        commands: after.commands.len(),
        entries: after.entries(),
    };
    write_lock(root, &lock)?;
    let diff = Diff::between_entries(&before, &lock.entries);
    Ok(Synced { lock, diff })
}

/// The source directory for a run: for a remote source, the cache checked out at the locked
/// commit (a local operation). `None` when not configured or never synced.
pub fn pinned_dir(root: &Path, cfg: &Config) -> (Option<PathBuf>, Vec<String>) {
    let mut warnings = vec![];
    let Some(d) = dir(root, cfg) else {
        return (None, warnings);
    };
    let Some(s) = configured(cfg) else {
        return (None, warnings);
    };
    if let Some(lock) = read_lock(root) {
        if lock.source != s {
            warnings.push(format!(
                "[subagents] source changed since the last sync ({} → {s}); run `nox subagents --sync`",
                lock.source
            ));
        } else if is_remote(s) && !lock.commit.is_empty() {
            let head = git(&d, &["rev-parse", "HEAD"]).unwrap_or_default();
            if head != lock.commit
                && git(&d, &["checkout", "-q", "--detach", "--force", &lock.commit]).is_err()
            {
                warnings.push(format!(
                    "locked commit {} is not in the cache; run `nox subagents --sync`",
                    &lock.commit[..lock.commit.len().min(12)]
                ));
            }
        }
    }
    (Some(d), warnings)
}
