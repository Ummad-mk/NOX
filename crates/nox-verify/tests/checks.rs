//! nox-verify: tier order, fail-fast, flaky rerun, missing program, allowlist, cwd jail, timeout.

use nox_protocol::{Check, CheckStatus, Expect, OracleTier};
use nox_verify::{run_checks, VerifyCfg};
use std::path::PathBuf;

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("nox-verify-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn cmd(id: &str, tier: OracleTier, argv: &[&str]) -> Check {
    Check::Command {
        id: id.into(),
        tier,
        argv: argv.iter().map(|s| s.to_string()).collect(),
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

fn cfg<'a>(wt: &'a std::path::Path, allowed: &'a [String], flaky: u32) -> VerifyCfg<'a> {
    VerifyCfg {
        worktree: wt,
        allowed_programs: allowed,
        default_check_timeout_s: 10,
        flaky_rerun: flaky,
        run_all_checks: false,
        shared_env: &NO_ENV,
        cache: None,
        sig: None,
    }
}

static NO_ENV: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();

fn allowed() -> Vec<String> {
    vec![
        "sh".into(),
        "true".into(),
        "false".into(),
        "nox-missing-prog".into(),
    ]
}

#[test]
fn tier_order_and_fail_fast() {
    let d = dir("order");
    let a = allowed();
    let checks = vec![
        cmd("c-o4", OracleTier::O4, &["true"]),
        cmd("c-o1", OracleTier::O1, &["false"]),
        Check::FileExists {
            id: "c-o2".into(),
            tier: OracleTier::O2,
            path: "x".into(),
        },
    ];
    let out = run_checks(&checks, &cfg(&d, &a, 0));
    assert_eq!(out.len(), 1, "fail-fast after the first (O1) failure");
    assert_eq!(out[0].check_id, "c-o1");
    assert_eq!(out[0].status, CheckStatus::Fail);
}

#[test]
fn flaky_rerun_passes_on_second_try() {
    let d = dir("flaky");
    let a = allowed();
    let marker = d.join("ran-once");
    let script = format!(
        "if [ -f '{m}' ]; then exit 0; else touch '{m}'; exit 1; fi",
        m = marker.display()
    );
    let out = run_checks(
        &[cmd("c1", OracleTier::O4, &["sh", "-c", &script])],
        &cfg(&d, &a, 2),
    );
    assert_eq!(out[0].status, CheckStatus::Flaky);
}

#[test]
fn missing_program_is_error_and_not_allowed_is_error() {
    let d = dir("missing");
    let a = allowed();
    let out = run_checks(
        &[cmd("c1", OracleTier::O1, &["nox-missing-prog"])],
        &cfg(&d, &a, 0),
    );
    assert_eq!(out[0].status, CheckStatus::Error);
    let out = run_checks(&[cmd("c2", OracleTier::O1, &["ls"])], &cfg(&d, &a, 0));
    assert_eq!(out[0].status, CheckStatus::Error);
    assert!(out[0].output.contains("allowed_programs"));
}

#[test]
fn cwd_cannot_escape_and_timeout_is_reported() {
    let d = dir("jail");
    let a = allowed();
    let mut c = cmd("c1", OracleTier::O1, &["true"]);
    if let Check::Command { cwd, .. } = &mut c {
        *cwd = "../..".into();
    }
    assert_eq!(
        run_checks(&[c], &cfg(&d, &a, 0))[0].status,
        CheckStatus::Error
    );
    let mut slow = cmd("c2", OracleTier::O1, &["sh", "-c", "sleep 30"]);
    if let Check::Command { timeout_s, .. } = &mut slow {
        *timeout_s = 1;
    }
    let start = std::time::Instant::now();
    assert_eq!(
        run_checks(&[slow], &cfg(&d, &a, 0))[0].status,
        CheckStatus::Timeout
    );
    assert!(start.elapsed().as_secs() < 5);
}

/// The Linux OOM killer ends a process with SIGKILL and prints nothing: the check output still says
/// `Killed`, which the classifier reads as OOM.
#[cfg(unix)]
#[test]
fn a_check_killed_by_sigkill_says_killed() {
    let d = dir("sigkill");
    let a = allowed();
    let out = run_checks(
        &[cmd("c1", OracleTier::O1, &["sh", "-c", "kill -9 $$"])],
        &cfg(&d, &a, 0),
    );
    assert_eq!(out[0].status, CheckStatus::Fail);
    assert!(out[0].output.contains("Killed"), "{}", out[0].output);
}

/// A cache that remembers checks by id.
#[derive(Default)]
struct MemCache(std::sync::Mutex<std::collections::HashSet<String>>);

impl nox_verify::PassCache for MemCache {
    fn passed(&self, c: &Check) -> bool {
        self.0.lock().unwrap().contains(c.id())
    }
    fn record(&self, c: &Check) {
        self.0.lock().unwrap().insert(c.id().to_string());
    }
}

fn runs(d: &std::path::Path) -> usize {
    std::fs::read_to_string(d.join("count"))
        .map(|s| s.lines().count())
        .unwrap_or(0)
}

#[test]
fn a_passed_command_check_is_not_run_again() {
    let d = dir("cache-hit");
    let a = allowed();
    let cache = MemCache::default();
    let check = cmd("c1", OracleTier::O1, &["sh", "-c", "echo x >> count"]);
    let mut c = cfg(&d, &a, 0);
    c.cache = Some(&cache);
    let first = run_checks(std::slice::from_ref(&check), &c);
    let second = run_checks(std::slice::from_ref(&check), &c);
    assert_eq!(first[0].status, CheckStatus::Pass);
    assert_eq!(second[0].status, CheckStatus::Pass, "a hit is a pass");
    assert_eq!(second[0].duration_ms, 0);
    assert_eq!(runs(&d), 1, "the second run came from the cache");
}

#[test]
fn only_a_plain_pass_is_cached() {
    let d = dir("cache-miss");
    let a = allowed();
    let cache = MemCache::default();
    let mut c = cfg(&d, &a, 0);
    c.cache = Some(&cache);
    let failing = cmd(
        "c1",
        OracleTier::O1,
        &["sh", "-c", "echo x >> count; exit 1"],
    );
    for _ in 0..2 {
        let out = run_checks(std::slice::from_ref(&failing), &c);
        assert_eq!(out[0].status, CheckStatus::Fail);
    }
    assert_eq!(runs(&d), 2, "a failure runs every time");
    // fails once, then passes on the rerun: flaky, not a pass
    let script = "if [ -f seen ]; then exit 0; else touch seen; exit 1; fi";
    let flaky = cmd("c2", OracleTier::O1, &["sh", "-c", script]);
    let mut c = cfg(&d, &a, 2);
    c.cache = Some(&cache);
    let out = run_checks(&[flaky], &c);
    assert_eq!(out[0].status, CheckStatus::Flaky);
    assert!(cache.0.lock().unwrap().is_empty(), "nothing was recorded");
}

#[test]
fn shared_env_reaches_checks_and_a_checks_own_env_wins() {
    let d = dir("shared-env");
    let a = allowed();
    let shared = std::collections::BTreeMap::from([
        ("NOX_A".to_string(), "shared".to_string()),
        ("NOX_B".to_string(), "shared".to_string()),
    ]);
    let mut check = cmd(
        "c1",
        OracleTier::O1,
        &["sh", "-c", "printf '%s,%s' \"$NOX_A\" \"$NOX_B\" > out"],
    );
    if let Check::Command { env, .. } = &mut check {
        *env = Some(std::collections::BTreeMap::from([(
            "NOX_B".to_string(),
            "own".to_string(),
        )]));
    }
    let mut c = cfg(&d, &a, 0);
    c.shared_env = &shared;
    let out = run_checks(&[check], &c);
    assert_eq!(out[0].status, CheckStatus::Pass);
    assert_eq!(
        std::fs::read_to_string(d.join("out")).unwrap(),
        "shared,own"
    );
}

/// Answers every signature check with one fixed status.
struct FixedSig(CheckStatus);

impl nox_verify::SigCheck for FixedSig {
    fn check(&self, contract: &str, _wt: &std::path::Path) -> (CheckStatus, String) {
        (self.0, format!("verdict for {contract}"))
    }
}

fn sig_check(id: &str, tier: OracleTier) -> Check {
    Check::Signature {
        id: id.into(),
        tier,
        contract: "C1".into(),
    }
}

#[test]
fn a_signature_check_without_a_checker_is_skipped_never_passed() {
    let d = dir("sig-none");
    let a = allowed();
    let out = run_checks(&[sig_check("s", OracleTier::O3)], &cfg(&d, &a, 0));
    assert_eq!(out[0].status, CheckStatus::Skipped);
}

#[test]
fn a_signature_check_takes_the_checkers_verdict_and_fails_fast_like_any_check() {
    let d = dir("sig-some");
    let a = allowed();
    let fail = FixedSig(CheckStatus::Fail);
    let mut c = cfg(&d, &a, 0);
    c.sig = Some(&fail);
    let checks = vec![
        sig_check("s", OracleTier::O3),
        cmd("later", OracleTier::O4, &["true"]),
    ];
    let out = run_checks(&checks, &c);
    assert_eq!(out.len(), 1, "O4 does not run after an O3 failure");
    assert_eq!(out[0].status, CheckStatus::Fail);
    assert_eq!(out[0].output, "verdict for C1");
}
