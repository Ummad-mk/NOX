//! Pass cache for command checks (5a.8): "this check already passed on exactly this tree".
//!
//! The key is the git tree of the worktree's committed `HEAD` plus the whole check (id, argv, cwd,
//! timeout, expectations, env), so changing any of them is a miss. A check that passed is remembered
//! with an empty marker file; failures and `flaky` results are never stored. The cache holds one
//! directory per run, so an upgraded toolchain or a changed machine never serves an old result into
//! a new run. It assumes a check's result depends on the committed code only: a check that reads the
//! network, the clock or untracked files should not be trusted to a cache.

use nox_exec::git;
use nox_protocol::Check;
use nox_verify::PassCache;
use std::path::{Path, PathBuf};

pub struct TreeCache {
    dir: PathBuf,
    wt: PathBuf,
    tree: String,
}

impl TreeCache {
    /// `None` (nothing cached, every check runs) when `wt` has uncommitted changes to tracked files
    /// or its tree cannot be read.
    pub fn open(dir: &Path, wt: &Path) -> Option<Self> {
        let cache = Self {
            dir: dir.to_path_buf(),
            wt: wt.to_path_buf(),
            tree: git::rev_parse(wt, "HEAD^{tree}").ok()?,
        };
        cache.clean().then_some(cache)
    }

    /// No uncommitted changes to tracked files.
    fn clean(&self) -> bool {
        git::run(&self.wt, &["status", "--porcelain", "--untracked-files=no"])
            .map(|o| o.ok() && o.stdout.trim().is_empty())
            .unwrap_or(false)
    }

    /// `None` if the check cannot be turned into a key: it is then never cached.
    fn marker(&self, check: &Check) -> Option<PathBuf> {
        let check = serde_json::to_string(check).ok()?;
        let key = blake3::hash(format!("{}\0{check}", self.tree).as_bytes());
        Some(self.dir.join(key.to_hex().as_str()))
    }
}

impl PassCache for TreeCache {
    fn passed(&self, check: &Check) -> bool {
        self.marker(check).is_some_and(|m| m.is_file())
    }

    fn record(&self, check: &Check) {
        // an earlier check of the set may have rewritten tracked files (a formatter, say): this
        // pass is then not a pass of the tree we keyed it under
        if !self.clean() {
            return;
        }
        let Some(marker) = self.marker(check) else {
            return;
        };
        // best effort: a cache that cannot be written only costs a rerun
        let _ = std::fs::create_dir_all(&self.dir);
        let _ = std::fs::write(marker, b"");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nox_protocol::{Expect, OracleTier};

    fn check(arg: &str) -> Check {
        Check::Command {
            id: "c1".into(),
            tier: OracleTier::O1,
            argv: vec!["sh".into(), "-c".into(), arg.into()],
            cwd: ".".into(),
            timeout_s: 10,
            expect: Expect {
                exit_code: 0,
                stdout_regex: None,
                stderr_regex_absent: None,
            },
            env: None,
        }
    }

    fn commit(repo: &Path, content: &str) {
        std::fs::write(repo.join("a.txt"), content).unwrap();
        git::commit_all(repo, "c", Some("NOX <nox@example.com>")).unwrap();
    }

    #[test]
    fn the_key_is_the_tree_and_the_whole_check() {
        let base = std::env::temp_dir().join(format!("nox-check-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let repo = base.join("repo");
        let cache = base.join("cache");
        std::fs::create_dir_all(&repo).unwrap();
        git::init(&repo, "main").unwrap();
        commit(&repo, "1\n");

        let c = check("true");
        let first = TreeCache::open(&cache, &repo).unwrap();
        assert!(!first.passed(&c));
        first.record(&c);
        assert!(first.passed(&c));
        assert!(
            !first.passed(&check("exit 0")),
            "another argv is another check"
        );

        // uncommitted changes to tracked files: no cache at all ...
        std::fs::write(repo.join("a.txt"), "dirty\n").unwrap();
        assert!(TreeCache::open(&cache, &repo).is_none());
        // ... and a pass seen after the files were rewritten is not stored
        std::fs::write(repo.join("a.txt"), "1\n").unwrap();
        let second = TreeCache::open(&cache, &repo).unwrap();
        let other = check("echo other");
        std::fs::write(repo.join("a.txt"), "rewritten by an earlier check\n").unwrap();
        second.record(&other);
        std::fs::write(repo.join("a.txt"), "1\n").unwrap();
        assert!(!second.passed(&other));

        // another tree misses ...
        commit(&repo, "2\n");
        assert!(!TreeCache::open(&cache, &repo).unwrap().passed(&c));
        // ... and the same content again is the same tree, even as a new commit
        commit(&repo, "1\n");
        assert!(TreeCache::open(&cache, &repo).unwrap().passed(&c));
        let _ = std::fs::remove_dir_all(&base);
    }
}
