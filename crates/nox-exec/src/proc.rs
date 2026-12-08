//! `nox-exec::proc`: process runner (NOX spec Phase 4 + 2.12 + F7). Spawn argv (no shell), cwd/env,
//! capture stdout/stderr **1 MiB per-stream cap** (excess dropped + marker), timeout, **kill whole process tree (F7)**.
//! Return `{status, exit_code, duration_ms, stdout_artifact?, stderr_artifact?}` (artifact writing left to nox-store).

use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const STREAM_CAP: usize = 1024 * 1024; // 1 MiB per stream
pub const TRUNCATION_MARKER: &str = "\n...[truncated: excess dropped]";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcStatus {
    Exited,
    Timeout,
    SpawnFailed,
    Killed,
}

#[derive(Clone, Debug)]
pub struct ProcOut {
    pub status: ProcStatus,
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
    /// artifact paths if caller wrote them (nox-store artifact store); None here
    pub stdout_artifact: Option<PathBuf>,
    pub stderr_artifact: Option<PathBuf>,
}

pub struct ProcSpec {
    pub argv: Vec<String>, // no shell
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>, // filtered; caller provides allowlist
    pub env_clear: bool,
    pub timeout: Duration,
}

/// Kill the entire process tree. Windows: `taskkill /PID <pid> /T /F` (F7 VERIFIED).
/// Unix: `run` spawns every child as the leader of its own process group (pgid == pid),
/// so `kill -KILL -- -<pgid>` reaches grandchildren too (F7 VERIFIED on macOS).
pub fn kill_tree(pid: u32) {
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

/// Run argv with timeout + tree-kill + 1 MiB caps. `argv[0]` must be allowed by caller (command allowlist; nox-core).
pub fn run(spec: &ProcSpec) -> ProcOut {
    if spec.argv.is_empty() {
        return spawn_failed();
    }
    let start = Instant::now();
    let mut cmd = Command::new(&spec.argv[0]);
    cmd.args(&spec.argv[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(cwd) = &spec.cwd {
        cmd.current_dir(cwd);
    }
    if spec.env_clear {
        cmd.env_clear();
    }
    for (k, v) in &spec.env {
        cmd.env(k, v);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }

    let mut child = match nox_protocol::spawn::spawn(&mut cmd) {
        Ok(c) => c,
        Err(_) => return spawn_failed(),
    };
    let pid = child.id();

    // spawn readers with caps
    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let out_handle = std::thread::spawn(move || read_capped(&mut stdout));
    let err_handle = std::thread::spawn(move || read_capped(&mut stderr));

    // wait with timeout
    let timeout = spec.timeout;
    let deadline = start + timeout;
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) => {
                if Instant::now() >= deadline {
                    timed_out = true;
                    kill_tree(pid);
                    break child.wait().ok();
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(_) => break None,
        }
    };

    let (stdout_bytes, stdout_truncated) = out_handle.join().unwrap_or_default();
    let (stderr_bytes, stderr_truncated) = err_handle.join().unwrap_or_default();
    let duration_ms = start.elapsed().as_millis() as u64;

    let (pstatus, exit_code) = if timed_out {
        (ProcStatus::Timeout, None)
    } else {
        match status {
            Some(s) => (ProcStatus::Exited, s.code()),
            None => (ProcStatus::Killed, None),
        }
    };

    ProcOut {
        status: pstatus,
        exit_code,
        duration_ms,
        stdout: stdout_bytes,
        stderr: stderr_bytes,
        stdout_truncated,
        stderr_truncated,
        stdout_artifact: None,
        stderr_artifact: None,
    }
}

fn read_capped<R: Read>(r: &mut R) -> (Vec<u8>, bool) {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 8192];
    let mut truncated = false;
    loop {
        match r.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                if buf.len() < STREAM_CAP {
                    let room = STREAM_CAP - buf.len();
                    let take = n.min(room);
                    buf.extend_from_slice(&tmp[..take]);
                    if n > take {
                        truncated = true;
                    }
                } else {
                    truncated = true;
                }
            }
            Err(_) => break,
        }
    }
    if truncated {
        buf.extend_from_slice(TRUNCATION_MARKER.as_bytes());
    }
    (buf, truncated)
}

fn spawn_failed() -> ProcOut {
    ProcOut {
        status: ProcStatus::SpawnFailed,
        exit_code: None,
        duration_ms: 0,
        stdout: vec![],
        stderr: vec![],
        stdout_truncated: false,
        stderr_truncated: false,
        stdout_artifact: None,
        stderr_artifact: None,
    }
}
