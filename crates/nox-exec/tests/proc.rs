//! `nox-exec::proc`: timeout kills the whole process tree (F7), output cap.

use nox_exec::proc::{run, ProcSpec, ProcStatus};
use std::time::Duration;

fn spec(argv: &[&str], timeout_ms: u64) -> ProcSpec {
    ProcSpec {
        argv: argv.iter().map(|s| s.to_string()).collect(),
        cwd: None,
        env: vec![],
        env_clear: false,
        timeout: Duration::from_millis(timeout_ms),
    }
}

#[cfg(unix)]
#[test]
fn timeout_kills_grandchildren() {
    // the grandchild inherits stdout; if it survived, reading stdout would block for 30 s
    let out = run(&spec(&["sh", "-c", "sleep 30 & echo $!; sleep 30"], 500));
    assert_eq!(out.status, ProcStatus::Timeout);
    assert!(out.duration_ms < 10_000, "took {} ms", out.duration_ms);
    let grandchild = String::from_utf8_lossy(&out.stdout).trim().to_string();
    assert!(!grandchild.is_empty());
    let alive = std::process::Command::new("kill")
        .args(["-0", &grandchild])
        .status()
        .unwrap()
        .success();
    assert!(!alive, "grandchild {grandchild} still alive");
}

#[cfg(unix)]
#[test]
fn exit_code_and_stream_cap() {
    let out = run(&spec(&["sh", "-c", "exit 3"], 10_000));
    assert_eq!(out.status, ProcStatus::Exited);
    assert_eq!(out.exit_code, Some(3));

    let out = run(&spec(&["sh", "-c", "head -c 2000000 /dev/zero"], 10_000));
    assert!(out.stdout_truncated);
    let cap = nox_exec::proc::STREAM_CAP;
    assert!(out.stdout.len() > cap && out.stdout.len() < cap + 100);
}

#[test]
fn missing_program_is_spawn_failed() {
    let out = run(&spec(&["nox-definitely-not-a-program"], 1_000));
    assert_eq!(out.status, ProcStatus::SpawnFailed);
}
