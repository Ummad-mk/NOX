//! nox-verify: check runner (command + file_exists + O3 signature through a `SigCheck`; no `SigCheck` -> skipped), tier order, fail-fast, flaky, allowlist, cwd jail.
//! NOX not the model decides pass/fail. §2.3.3 + §2.12. nox-verify can't use nox-exec::proc (§1.6 same-rank); own minimal spawn.
//! (Full 1MiB caps + tree-kill live in nox-exec::proc; wiring nox-verify->nox-exec is §1.6-forbidden; runtime composes both.)

use nox_protocol::{Check, CheckStatus, OracleTier};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

pub struct CheckOutcome {
    pub check_id: String,
    pub status: CheckStatus,
    pub duration_ms: u64,
    pub output: String,
}

/// Remembers command checks that already passed on exactly this code (5a.8). A hit is reported as
/// a pass without running the command; only a plain `pass` is ever recorded, never `flaky` or a
/// failure.
pub trait PassCache {
    fn passed(&self, check: &Check) -> bool;
    fn record(&self, check: &Check);
}

/// Judges `signature` checks (spec 2.3.3, O3): the design's contracts live outside this crate, so
/// the caller supplies the check. Without one a signature check is `skipped`, never `pass`.
pub trait SigCheck: Send + Sync {
    /// status and one-line output for `contract` as found in `worktree`
    fn check(&self, contract: &str, worktree: &Path) -> (CheckStatus, String);
}

pub struct VerifyCfg<'a> {
    pub worktree: &'a Path,
    pub allowed_programs: &'a [String],
    pub default_check_timeout_s: u64,
    pub flaky_rerun: u32,
    pub run_all_checks: bool,
    /// set for every command check (e.g. `CARGO_TARGET_DIR`); a check's own `env` wins
    pub shared_env: &'a BTreeMap<String, String>,
    pub cache: Option<&'a dyn PassCache>,
    pub sig: Option<&'a dyn SigCheck>,
    // `verification.network_for_checks` etc handled by nox-exec sandbox; recorded.
}

/// Run checks sorted by tier ascending (O1 first); stop first fail/error/timeout unless run_all_checks.
/// `signature` -> `cfg.sig`, else `skipped`. `file_exists`. `command` allowlist + cwd jail + argv-no-shell + timeout.
pub fn run_checks(checks: &[Check], cfg: &VerifyCfg) -> Vec<CheckOutcome> {
    let mut ordered: Vec<&Check> = checks.iter().collect();
    ordered.sort_by_key(|c| c.tier());
    let mut out = Vec::new();
    for c in ordered {
        let o = run_cached(c, cfg);
        let failed = matches!(
            o.status,
            CheckStatus::Fail | CheckStatus::Error | CheckStatus::Timeout
        );
        out.push(o);
        if failed && !cfg.run_all_checks {
            break;
        } // fail-fast
    }
    out
}

/// `run_one`, except that a command check the cache has seen pass is not run again.
fn run_cached(c: &Check, cfg: &VerifyCfg) -> CheckOutcome {
    let cache = match (c, cfg.cache) {
        (Check::Command { .. }, Some(cache)) => cache,
        _ => return run_one(c, cfg),
    };
    if cache.passed(c) {
        return CheckOutcome {
            check_id: c.id().to_string(),
            status: CheckStatus::Pass,
            duration_ms: 0,
            output: String::new(),
        };
    }
    let o = run_one(c, cfg);
    if o.status == CheckStatus::Pass {
        cache.record(c);
    }
    o
}

fn run_one(c: &Check, cfg: &VerifyCfg) -> CheckOutcome {
    let id = c.id().to_string();
    match c {
        Check::FileExists { path, .. } => {
            let safe = jail_path(cfg.worktree, path);
            let status = if safe.map(|p| p.exists()).unwrap_or(false) {
                CheckStatus::Pass
            } else {
                CheckStatus::Fail
            };
            CheckOutcome {
                check_id: id,
                status,
                duration_ms: 0,
                output: String::new(),
            }
        }
        Check::Signature { contract, .. } => {
            let (status, output) = match cfg.sig {
                Some(s) => s.check(contract, cfg.worktree),
                None => (
                    CheckStatus::Skipped,
                    "O3 signature skipped (no checker)".into(),
                ),
            };
            CheckOutcome {
                check_id: id,
                status,
                duration_ms: 0,
                output,
            }
        }
        Check::Command {
            argv,
            cwd,
            timeout_s,
            expect,
            env,
            ..
        } => {
            let start = Instant::now();
            // command allowlist
            if argv.is_empty() || !cfg.allowed_programs.iter().any(|p| p == &argv[0]) {
                return CheckOutcome {
                    check_id: id,
                    status: CheckStatus::Error,
                    duration_ms: 0,
                    output: format!(
                        "argv[0] `{}` not in checks.allowed_programs",
                        argv.first().cloned().unwrap_or_default()
                    ),
                };
            }
            // cwd jail (relative to worktree; must not escape)
            let cwd_path = match jail_path(cfg.worktree, cwd) {
                Some(p) => p,
                None => {
                    return CheckOutcome {
                        check_id: id,
                        status: CheckStatus::Error,
                        duration_ms: 0,
                        output: "cwd escapes worktree".into(),
                    }
                }
            };
            let timeout = Duration::from_secs(
                *timeout_s
                    .max(&1)
                    .min(&cfg.default_check_timeout_s.max(1))
                    .max(&1),
            );
            let make_cmd = || {
                let mut cmd = Command::new(&argv[0]);
                cmd.args(&argv[1..]).current_dir(&cwd_path);
                cmd.envs(cfg.shared_env);
                if let Some(envs) = env {
                    cmd.envs(envs);
                }
                cmd
            };
            let result = run_timeout(make_cmd(), timeout);
            let duration_ms = start.elapsed().as_millis() as u64;
            let (code, mut output, timed_out, spawn_failed) = result;
            if spawn_failed && output.trim().is_empty() {
                output = format!(
                    "cannot run `{}`: program not found or not executable",
                    argv[0]
                );
            }
            // flaky rerun
            let base_status = classify_cmd(
                timed_out,
                code,
                &output,
                expect.exit_code,
                expect.stdout_regex.as_deref(),
                expect.stderr_regex_absent.as_deref(),
                spawn_failed,
            );
            if base_status == CheckStatus::Fail && cfg.flaky_rerun > 0 {
                // rerun up to flaky_rerun; if any pass -> flaky
                for _ in 0..cfg.flaky_rerun {
                    let (code2, output2, to2, sf2) = run_timeout(make_cmd(), timeout);
                    if classify_cmd(
                        to2,
                        code2,
                        &output2,
                        expect.exit_code,
                        expect.stdout_regex.as_deref(),
                        expect.stderr_regex_absent.as_deref(),
                        sf2,
                    ) == CheckStatus::Pass
                    {
                        return CheckOutcome {
                            check_id: id,
                            status: CheckStatus::Flaky,
                            duration_ms,
                            output,
                        };
                    }
                }
            }
            CheckOutcome {
                check_id: id,
                status: base_status,
                duration_ms,
                output,
            }
        }
    }
}

fn classify_cmd(
    timed_out: bool,
    code: Option<i32>,
    output: &str,
    expect_code: i32,
    stdout_regex: Option<&str>,
    stderr_absent: Option<&str>,
    spawn_failed: bool,
) -> CheckStatus {
    if timed_out {
        return CheckStatus::Timeout;
    }
    if spawn_failed {
        return CheckStatus::Error;
    } // could not run: missing program / spawn failure
    let exit_ok = code == Some(expect_code);
    let regex_ok = stdout_regex
        .map(|re| regex_lite(output, re))
        .unwrap_or(true);
    let absent_ok = stderr_absent
        .map(|re| !regex_lite(output, re))
        .unwrap_or(true);
    if exit_ok && regex_ok && absent_ok {
        CheckStatus::Pass
    } else {
        CheckStatus::Fail
    }
}

fn regex_lite(hay: &str, pat: &str) -> bool {
    hay.contains(pat)
        || regex::Regex::new(pat)
            .map(|r| r.is_match(hay))
            .unwrap_or(false)
}

fn run_timeout(mut cmd: Command, timeout: Duration) -> (Option<i32>, String, bool, bool) {
    use std::io::Read;
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = match nox_protocol::spawn::spawn(&mut cmd) {
        Ok(c) => c,
        Err(_) => return (None, String::new(), false, true),
    };
    let pid = child.id();
    let mut outp = child.stdout.take().unwrap();
    let mut errp = child.stderr.take().unwrap();
    let oh = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = outp.read_to_end(&mut b);
        b
    });
    let eh = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = errp.read_to_end(&mut b);
        b
    });
    let start = Instant::now();
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) => {
                if start.elapsed() >= timeout {
                    timed_out = true;
                    kill(pid);
                    break child.wait().ok();
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(_) => break None,
        }
    };
    let mut output = String::from_utf8_lossy(&oh.join().unwrap_or_default()).into_owned();
    output.push_str(&String::from_utf8_lossy(&eh.join().unwrap_or_default()));
    // the Linux OOM killer ends a process with SIGKILL and prints nothing itself: say what a shell
    // would, so the classifier's OOM rule (`Killed`) sees it
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if !timed_out && status.and_then(|s| s.signal()) == Some(9) {
            output.push_str("\nKilled (signal 9)\n");
        }
    }
    let code = if timed_out {
        None
    } else {
        status.and_then(|s| s.code())
    };
    (code, output, timed_out, false)
}

fn kill(pid: u32) {
    #[cfg(windows)]
    {
        let _ = nox_protocol::spawn::quiet_status(Command::new("taskkill").args([
            "/PID",
            &pid.to_string(),
            "/T",
            "/F",
        ]));
    }
    #[cfg(unix)]
    {
        let _ = nox_protocol::spawn::quiet_status(Command::new("kill").args([
            "-KILL",
            "--",
            &format!("-{pid}"),
        ]));
        let _ = nox_protocol::spawn::quiet_status(
            Command::new("kill").args(["-KILL", &pid.to_string()]),
        );
    }
}

/// Path jail: `path` relative to worktree; reject `..`/absolute escaping. (nox-core no I/O; here verify.)
pub fn jail_path(worktree: &Path, rel: &str) -> Option<PathBuf> {
    let rel = rel.replace('\\', "/");
    let p = Path::new(&rel);
    if p.is_absolute() {
        return None;
    }
    let mut cur = worktree.to_path_buf();
    for comp in p.components() {
        match comp {
            Component::Normal(c) => cur.push(c),
            Component::CurDir => {}
            Component::ParentDir => {
                if !cur.pop() || !cur.starts_with(worktree) {
                    return None;
                }
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if cur.starts_with(worktree) {
        Some(cur)
    } else {
        None
    }
}

pub fn tier_order(c: &[Check]) -> Vec<OracleTier> {
    let mut v: Vec<_> = c.iter().map(|x| x.tier()).collect();
    v.sort();
    v
}
