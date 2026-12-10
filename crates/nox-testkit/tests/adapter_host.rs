//! `nox-exec::adapter_host` against the real `mock-adapter` binary (NOX spec 2.10).

use nox_exec::adapter_host::{AdapterError, AdapterHost, AdapterSpec, RunLimits, RunOutcome};
use nox_protocol::{AdapterStatus, EditFormat, RunTaskModel, RunTaskParams};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("nox-ah-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn host(dir: &Path, script: serde_json::Value) -> AdapterHost {
    let path = dir.join("script.json");
    std::fs::write(&path, script.to_string()).unwrap();
    AdapterHost::spawn(&AdapterSpec {
        argv: vec![
            env!("CARGO_BIN_EXE_mock-adapter").into(),
            "--script".into(),
            path.to_string_lossy().into(),
        ],
        cwd: dir.to_path_buf(),
        env_allow: vec![],
        env: vec![],
        init_timeout: Duration::from_secs(10),
    })
    .unwrap()
}

fn params(dir: &Path, task: &str, attempt: u32) -> RunTaskParams {
    RunTaskParams {
        task_id: task.into(),
        attempt,
        candidate: 1,
        workdir: dir.to_string_lossy().into(),
        prompt: "do it".into(),
        model: RunTaskModel {
            id: "mock".into(),
            endpoint: String::new(),
            api_key_env: String::new(),
        },
        edit_format: EditFormat::WholeFile,
        allowed_write_globs: vec!["**".into()],
        timeout_s: 30,
    }
}

fn limits(timeout_ms: u64) -> RunLimits {
    RunLimits {
        timeout: Duration::from_millis(timeout_ms),
        stall: None,
        grace: Duration::from_millis(200),
    }
}

fn alive(pid: u32) -> bool {
    std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[test]
fn run_task_edits_files_and_streams_progress() {
    let d = tmp("ok");
    let mut h = host(
        &d,
        serde_json::json!({"tasks":{"T1":[
            {"delay_ms":60,"progress":["reading","editing a.py"],"write":{"pkg/a.py":"x = 1\n"},"summary":"done"}
        ]}}),
    );
    assert_eq!(h.info.name, "mock");
    assert!(h.info.capabilities.cancel && h.info.capabilities.streaming_progress);
    let mut seen = vec![];
    let out = h.run_task(
        &params(&d, "T1", 1),
        limits(5000),
        &AtomicBool::new(false),
        |m| seen.push(m.to_string()),
    );
    match out {
        RunOutcome::Completed(r) => {
            assert_eq!(r.status, AdapterStatus::Completed);
            assert_eq!(r.summary, "done");
        }
        o => panic!("{o:?}"),
    }
    assert_eq!(seen, vec!["reading", "editing a.py"]);
    assert_eq!(
        std::fs::read_to_string(d.join("pkg/a.py")).unwrap(),
        "x = 1\n"
    );
    h.shutdown(Duration::from_secs(2));
}

#[test]
fn attempt_selects_script_step_and_last_repeats() {
    let d = tmp("steps");
    let script = serde_json::json!({"tasks":{"T1":[{"status":"gave_up"},{"status":"completed"}]}});
    for (attempt, want) in [
        (1, AdapterStatus::GaveUp),
        (2, AdapterStatus::Completed),
        (5, AdapterStatus::Completed),
    ] {
        let mut h = host(&d, script.clone());
        match h.run_task(
            &params(&d, "T1", attempt),
            limits(5000),
            &AtomicBool::new(false),
            |_| {},
        ) {
            RunOutcome::Completed(r) => assert_eq!(r.status, want, "attempt {attempt}"),
            o => panic!("{o:?}"),
        }
    }
}

#[test]
fn crash_is_reported_with_stderr() {
    let d = tmp("crash");
    let mut h = host(&d, serde_json::json!({"tasks":{"T1":[{"crash":true}]}}));
    let out = h.run_task(
        &params(&d, "T1", 1),
        limits(5000),
        &AtomicBool::new(false),
        |_| {},
    );
    match &out {
        RunOutcome::Crashed { stderr_tail } => assert!(stderr_tail.contains("scripted crash")),
        o => panic!("{o:?}"),
    }
    assert!(out.is_infra());
}

/// A chatty adapter: the crash message comes after more stderr than NOX keeps (256 KB).
#[test]
fn crash_tail_is_the_end_of_a_long_stderr() {
    let d = tmp("crash-noise");
    let mut h = host(
        &d,
        serde_json::json!({"tasks":{"T1":[{"crash":true,"stderr_noise":600_000}]}}),
    );
    let out = h.run_task(
        &params(&d, "T1", 1),
        limits(5000),
        &AtomicBool::new(false),
        |_| {},
    );
    match &out {
        RunOutcome::Crashed { stderr_tail } => assert!(
            stderr_tail.contains("scripted crash"),
            "{}",
            &stderr_tail[stderr_tail.len().saturating_sub(200)..]
        ),
        o => panic!("{o:?}"),
    }
}

#[test]
fn hang_times_out_and_kills_the_tree() {
    let d = tmp("hang");
    let mut h = host(&d, serde_json::json!({"tasks":{"T1":[{"hang":true}]}}));
    let pid = h.pid();
    let start = Instant::now();
    let out = h.run_task(
        &params(&d, "T1", 1),
        limits(300),
        &AtomicBool::new(false),
        |_| {},
    );
    assert!(matches!(out, RunOutcome::Timeout), "{out:?}");
    assert!(start.elapsed() < Duration::from_secs(3));
    std::thread::sleep(Duration::from_millis(100));
    assert!(!alive(pid), "adapter process still alive after timeout");
}

#[test]
fn cancel_flag_cancels() {
    let d = tmp("cancel");
    let mut h = host(&d, serde_json::json!({"tasks":{"T1":[{"delay_ms":10000}]}}));
    let flag = std::sync::Arc::new(AtomicBool::new(false));
    let f2 = flag.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        f2.store(true, std::sync::atomic::Ordering::SeqCst);
    });
    let start = Instant::now();
    let out = h.run_task(&params(&d, "T1", 1), limits(20_000), &flag, |_| {});
    assert!(matches!(out, RunOutcome::Cancelled), "{out:?}");
    assert!(start.elapsed() < Duration::from_secs(3));
}

#[test]
fn stall_without_progress_is_detected() {
    let d = tmp("stall");
    let mut h = host(&d, serde_json::json!({"tasks":{"T1":[{"delay_ms":5000}]}}));
    let out = h.run_task(
        &params(&d, "T1", 1),
        RunLimits {
            timeout: Duration::from_secs(20),
            stall: Some(Duration::from_millis(300)),
            grace: Duration::from_millis(100),
        },
        &AtomicBool::new(false),
        |_| {},
    );
    assert!(matches!(out, RunOutcome::Stalled), "{out:?}");
}

#[test]
fn rpc_errors_map_to_infra() {
    let d = tmp("rpc");
    let mut h = host(
        &d,
        serde_json::json!({"tasks":{"T1":[{"rpc_error":{"code":-32001,"message":"model unreachable"}}],
                                     "T2":[{"rpc_error":{"code":-32005,"message":"boom"}}]}}),
    );
    let out = h.run_task(
        &params(&d, "T1", 1),
        limits(5000),
        &AtomicBool::new(false),
        |_| {},
    );
    assert!(out.is_infra(), "{out:?}");
    let mut h = host(
        &d,
        serde_json::json!({"tasks":{"T2":[{"rpc_error":{"code":-32005,"message":"boom"}}]}}),
    );
    let out = h.run_task(
        &params(&d, "T2", 1),
        limits(5000),
        &AtomicBool::new(false),
        |_| {},
    );
    assert!(matches!(&out, RunOutcome::RpcError(e) if e.code == -32005));
    assert!(!out.is_infra());
}

#[test]
fn protocol_mismatch_is_rejected() {
    let d = tmp("mismatch");
    let reply = r#"{"jsonrpc":"2.0","id":1,"result":{"protocol_version":"2","name":"x","version":"0","capabilities":{"cancel":false,"streaming_progress":false,"models":[],"edit_formats":[]}}}"#;
    let err = AdapterHost::spawn(&AdapterSpec {
        argv: vec![
            "sh".into(),
            "-c".into(),
            format!("read l; echo '{reply}'; sleep 5"),
        ],
        cwd: d.clone(),
        env_allow: vec![],
        env: vec![],
        init_timeout: Duration::from_secs(5),
    })
    .err()
    .expect("mismatch must fail");
    assert!(
        matches!(err, AdapterError::ProtocolMismatch { .. }),
        "{err}"
    );
    assert_eq!(err.code(), "ADAPTER_PROTOCOL_MISMATCH");
}

#[test]
fn missing_adapter_binary_is_not_found() {
    let d = tmp("missing");
    let err = AdapterHost::spawn(&AdapterSpec {
        argv: vec!["/nonexistent/nox-adapter".into()],
        cwd: d,
        env_allow: vec![],
        env: vec![],
        init_timeout: Duration::from_secs(1),
    })
    .err()
    .unwrap();
    assert_eq!(err.code(), "ADAPTER_NOT_FOUND");
}

#[test]
fn env_is_filtered_to_allowlist() {
    let d = tmp("env");
    std::env::set_var("NOX_TEST_SECRET_SHOULD_NOT_LEAK", "1");
    let out = d.join("env.txt");
    let reply = r#"{"jsonrpc":"2.0","id":1,"result":{"protocol_version":"1","name":"envdump","version":"0","capabilities":{"cancel":false,"streaming_progress":false,"models":[],"edit_formats":[]}}}"#;
    let h = AdapterHost::spawn(&AdapterSpec {
        argv: vec![
            "sh".into(),
            "-c".into(),
            format!("env > '{}'; read l; echo '{reply}'; sleep 5", out.display()),
        ],
        cwd: d.clone(),
        env_allow: vec![],
        env: vec![("NOX_EXPLICIT".into(), "yes".into())],
        init_timeout: Duration::from_secs(5),
    })
    .unwrap();
    drop(h);
    let env = std::fs::read_to_string(out).unwrap();
    assert!(!env.contains("NOX_TEST_SECRET_SHOULD_NOT_LEAK"));
    assert!(env.contains("NOX_EXPLICIT=yes"));
    assert!(env.contains("PATH="));
}

/// The adapter's environment is cleared, but Windows programs cannot work without SYSTEMROOT,
/// APPDATA and TEMP, so those come through.
#[cfg(windows)]
#[test]
fn windows_adapter_keeps_the_system_variables() {
    let d = tmp("winenv");
    // `cmd /c set` prints the environment it got to stderr and exits without `initialize`
    let r = AdapterHost::spawn(&AdapterSpec {
        argv: vec!["cmd".into(), "/c".into(), "set 1>&2".into()],
        cwd: d.clone(),
        env_allow: vec![],
        env: vec![],
        init_timeout: Duration::from_secs(10),
    });
    let Err(AdapterError::InitCrashed(env)) = r else {
        panic!("expected the adapter to exit during initialize");
    };
    let env = env.to_uppercase();
    for k in ["SYSTEMROOT=", "APPDATA=", "TEMP="] {
        assert!(env.contains(k), "{k} missing: {env}");
    }
}
