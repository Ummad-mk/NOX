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
    }
}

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
