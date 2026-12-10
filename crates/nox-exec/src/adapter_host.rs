//! `nox-exec::adapter_host`: JSON-RPC 2.0 client for the adapter protocol (NOX spec 2.10).
//! One adapter process per attempt: line-delimited JSON over stdin/stdout, request/response
//! correlation by id, `progress` notifications, per-request timeout, stall watchdog,
//! `cancel` → grace → process-tree kill (F7), `shutdown`. Stderr is captured as logs, never parsed.

use crate::proc::kill_tree;
use nox_protocol::{
    rpc_error, AdapterStatus, CancelParams, InitializeParams, InitializeResult, JsonRpcError,
    RunTaskParams, RunTaskResult, PROTOCOL_VERSION,
};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Environment variables always passed to adapters (spec 2.10 "env filtered to an allowlist").
pub const BASE_ENV_ALLOWLIST: &[&str] = &["PATH", "HOME", "LANG", "USER", "TMPDIR", "TERM"];
const STDERR_CAP: usize = 256 * 1024;

#[derive(Clone, Debug)]
pub struct AdapterSpec {
    pub argv: Vec<String>,
    pub cwd: PathBuf,
    /// extra variable names copied from NOX's environment
    pub env_allow: Vec<String>,
    /// explicit variables (e.g. the mock adapter's script path)
    pub env: Vec<(String, String)>,
    pub init_timeout: Duration,
}

#[derive(Debug, thiserror::Error)]
pub enum AdapterError {
    #[error("adapter could not be started: {0}")]
    Spawn(String),
    /// the program does not exist or is not executable (will not fix itself)
    #[error("adapter program not found: {0}")]
    NotFound(String),
    #[error("adapter did not answer `initialize` in time")]
    InitTimeout,
    #[error("adapter exited during `initialize`: {0}")]
    InitCrashed(String),
    #[error("adapter protocol_version {got} != {want}")]
    ProtocolMismatch { got: String, want: String },
    #[error("adapter `initialize` failed: {0}")]
    InitFailed(String),
}

impl AdapterError {
    pub fn code(&self) -> &'static str {
        match self {
            AdapterError::Spawn(_) => "ADAPTER_SPAWN_FAILED",
            AdapterError::NotFound(_) => "ADAPTER_NOT_FOUND",
            AdapterError::InitTimeout => "ADAPTER_INIT_TIMEOUT",
            AdapterError::InitCrashed(_) => "ADAPTER_CRASHED",
            AdapterError::ProtocolMismatch { .. } => "ADAPTER_PROTOCOL_MISMATCH",
            AdapterError::InitFailed(_) => "ADAPTER_INIT_FAILED",
        }
    }
}

/// Limits for one `run_task` call.
#[derive(Clone, Copy, Debug)]
pub struct RunLimits {
    pub timeout: Duration,
    /// no `progress` for this long (only when the adapter advertises `streaming_progress`) → stall
    pub stall: Option<Duration>,
    /// wait after `cancel` before killing the tree
    pub grace: Duration,
}

#[derive(Clone, Debug)]
pub enum RunOutcome {
    /// the adapter answered; `status` is its own (untrusted) claim
    Completed(RunTaskResult),
    /// JSON-RPC error object returned by the adapter
    RpcError(JsonRpcError),
    Timeout,
    Stalled,
    Cancelled,
    /// process exited / closed stdout without answering
    Crashed {
        stderr_tail: String,
    },
}

impl RunOutcome {
    /// `-32001`/`-32002` are infrastructure problems (spec 2.10).
    pub fn is_infra(&self) -> bool {
        match self {
            RunOutcome::Crashed { .. } => true,
            RunOutcome::RpcError(e) => {
                e.code == rpc_error::MODEL_UNREACHABLE || e.code == rpc_error::RATE_LIMITED
            }
            _ => false,
        }
    }
}

enum Incoming {
    Response {
        id: u64,
        result: Option<Value>,
        error: Option<JsonRpcError>,
    },
    Notification {
        method: String,
        params: Value,
    },
    Eof,
}

pub struct AdapterHost {
    child: Child,
    stdin: Option<ChildStdin>,
    rx: Receiver<Incoming>,
    next_id: u64,
    stderr: Arc<Mutex<Vec<u8>>>,
    stderr_reader: Option<std::thread::JoinHandle<()>>,
    pub info: InitializeResult,
}

impl AdapterHost {
    /// Spawn the adapter and perform `initialize` (protocol version must match, else exit code 6 upstream).
    pub fn spawn(spec: &AdapterSpec) -> Result<AdapterHost, AdapterError> {
        if spec.argv.is_empty() {
            return Err(AdapterError::Spawn("empty adapter argv".into()));
        }
        let mut cmd = Command::new(&spec.argv[0]);
        cmd.args(&spec.argv[1..])
            .current_dir(&spec.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env_clear();
        // Windows programs need these to start sockets (SYSTEMROOT), find their login and config
        // (APPDATA, USERPROFILE) and a temp dir; without them a real agent CLI fails
        #[cfg(windows)]
        const PLATFORM_ENV: &[&str] = &[
            "SYSTEMROOT",
            "WINDIR",
            "COMSPEC",
            "PATHEXT",
            "TEMP",
            "TMP",
            "USERPROFILE",
            "APPDATA",
            "LOCALAPPDATA",
            "PROGRAMDATA",
        ];
        #[cfg(not(windows))]
        const PLATFORM_ENV: &[&str] = &[];
        for k in BASE_ENV_ALLOWLIST
            .iter()
            .chain(PLATFORM_ENV)
            .map(|s| s.to_string())
            .chain(spec.env_allow.iter().cloned())
        {
            if let Ok(v) = std::env::var(&k) {
                cmd.env(&k, v);
            }
        }
        for (k, v) in &spec.env {
            cmd.env(k, v);
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        let mut child = nox_protocol::spawn::spawn(&mut cmd).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound | std::io::ErrorKind::PermissionDenied => {
                AdapterError::NotFound(format!("{}: {e}", spec.argv[0]))
            }
            _ => AdapterError::Spawn(format!("{}: {e}", spec.argv[0])),
        })?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().expect("piped stdout");
        let mut stderr_pipe = child.stderr.take().expect("piped stderr");

        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if let Some(msg) = parse_incoming(&line) {
                    if tx.send(msg).is_err() {
                        return;
                    }
                }
            }
            let _ = tx.send(Incoming::Eof);
        });
        let stderr = Arc::new(Mutex::new(Vec::new()));
        let sink = stderr.clone();
        let stderr_reader = std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = stderr_pipe.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let mut s = sink.lock().unwrap();
                s.extend_from_slice(&buf[..n]);
                // keep the newest output: the end of stderr is where a crash explains itself
                if s.len() > 2 * STDERR_CAP {
                    let excess = s.len() - STDERR_CAP;
                    s.drain(..excess);
                }
            }
        });

        let mut host = AdapterHost {
            child,
            stdin,
            rx,
            next_id: 1,
            stderr,
            stderr_reader: Some(stderr_reader),
            info: InitializeResult {
                protocol_version: String::new(),
                name: String::new(),
                version: String::new(),
                capabilities: nox_protocol::AdapterCapabilities {
                    cancel: false,
                    streaming_progress: false,
                    models: vec![],
                    edit_formats: vec![],
                },
            },
        };
        let params = serde_json::to_value(InitializeParams {
            protocol_version: PROTOCOL_VERSION.into(),
            nox_version: env!("CARGO_PKG_VERSION").into(),
        })
        .unwrap();
        let id = host.send("initialize", params);
        let deadline = Instant::now() + spec.init_timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match host.rx.recv_timeout(left) {
                Ok(Incoming::Response {
                    id: rid,
                    result,
                    error,
                }) if rid == id => {
                    if let Some(e) = error {
                        host.kill();
                        return Err(AdapterError::InitFailed(e.message));
                    }
                    let info: InitializeResult =
                        serde_json::from_value(result.unwrap_or(Value::Null)).map_err(|e| {
                            AdapterError::InitFailed(format!("bad initialize result: {e}"))
                        })?;
                    if info.protocol_version != PROTOCOL_VERSION {
                        host.kill();
                        return Err(AdapterError::ProtocolMismatch {
                            got: info.protocol_version,
                            want: PROTOCOL_VERSION.into(),
                        });
                    }
                    host.info = info;
                    return Ok(host);
                }
                Ok(Incoming::Eof) => {
                    let tail = host.stderr_tail();
                    host.kill();
                    return Err(AdapterError::InitCrashed(tail));
                }
                Ok(_) => continue,
                Err(_) => {
                    host.kill();
                    return Err(AdapterError::InitTimeout);
                }
            }
        }
    }

    fn send(&mut self, method: &str, params: Value) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let msg = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
        self.write_line(&msg);
        id
    }

    fn write_line(&mut self, msg: &Value) {
        if let Some(stdin) = self.stdin.as_mut() {
            let mut line = msg.to_string();
            line.push('\n');
            let _ = stdin.write_all(line.as_bytes());
            let _ = stdin.flush();
        }
    }

    /// `run_task`; returns when the adapter answers, crashes, times out, stalls or `cancel` is set.
    /// `on_progress` receives every `progress` message (heartbeat for the stall watchdog).
    pub fn run_task(
        &mut self,
        params: &RunTaskParams,
        limits: RunLimits,
        cancel: &AtomicBool,
        mut on_progress: impl FnMut(&str),
    ) -> RunOutcome {
        let id = self.send("run_task", serde_json::to_value(params).unwrap());
        let start = Instant::now();
        let mut last_activity = Instant::now();
        let stall = if self.info.capabilities.streaming_progress {
            limits.stall
        } else {
            None
        };
        loop {
            if cancel.load(Ordering::SeqCst) {
                self.cancel_and_kill(params, limits.grace, id);
                return RunOutcome::Cancelled;
            }
            if start.elapsed() >= limits.timeout {
                self.cancel_and_kill(params, limits.grace, id);
                return RunOutcome::Timeout;
            }
            if let Some(st) = stall {
                if last_activity.elapsed() >= st {
                    self.cancel_and_kill(params, limits.grace, id);
                    return RunOutcome::Stalled;
                }
            }
            match self.rx.recv_timeout(Duration::from_millis(50)) {
                Ok(Incoming::Response {
                    id: rid,
                    result,
                    error,
                }) if rid == id => {
                    if let Some(e) = error {
                        return RunOutcome::RpcError(e);
                    }
                    return match serde_json::from_value::<RunTaskResult>(
                        result.unwrap_or(Value::Null),
                    ) {
                        Ok(r) => RunOutcome::Completed(r),
                        Err(e) => RunOutcome::RpcError(JsonRpcError {
                            code: rpc_error::INTERNAL_ADAPTER_ERROR,
                            message: format!("bad run_task result: {e}"),
                            data: None,
                        }),
                    };
                }
                Ok(Incoming::Notification { method, params: p }) => {
                    if method == "progress" {
                        last_activity = Instant::now();
                        let m = p.get("message").and_then(|m| m.as_str()).unwrap_or("");
                        on_progress(m);
                    }
                }
                Ok(Incoming::Response { .. }) => {}
                Ok(Incoming::Eof) => {
                    let _ = self.child.wait();
                    return RunOutcome::Crashed {
                        stderr_tail: self.stderr_tail(),
                    };
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    return RunOutcome::Crashed {
                        stderr_tail: self.stderr_tail(),
                    }
                }
            }
        }
    }

    /// Send `cancel`, wait up to `grace` for the adapter to stop answering `run_task`, then kill the tree.
    fn cancel_and_kill(&mut self, p: &RunTaskParams, grace: Duration, run_id: u64) {
        if self.info.capabilities.cancel {
            let params = serde_json::to_value(CancelParams {
                task_id: p.task_id.clone(),
                attempt: p.attempt,
                candidate: p.candidate,
            })
            .unwrap();
            self.send("cancel", params);
            let deadline = Instant::now() + grace;
            while Instant::now() < deadline {
                match self.rx.recv_timeout(Duration::from_millis(20)) {
                    Ok(Incoming::Response { id, .. }) if id == run_id => break,
                    Ok(Incoming::Eof) => break,
                    _ => {}
                }
            }
        }
        self.kill();
    }

    /// `shutdown`, close stdin, kill after `wait`.
    pub fn shutdown(mut self, wait: Duration) {
        self.send("shutdown", Value::Null);
        self.stdin.take();
        let deadline = Instant::now() + wait;
        while Instant::now() < deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        self.kill();
    }

    pub fn kill(&mut self) {
        kill_tree(self.child.id());
        let _ = self.child.wait();
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn stderr_tail(&self) -> String {
        // after a crash the reader may still be draining the pipe: give it a moment to finish
        if let Some(r) = &self.stderr_reader {
            let until = Instant::now() + Duration::from_millis(500);
            while !r.is_finished() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        let s = self.stderr.lock().unwrap();
        let start = s.len().saturating_sub(4000);
        String::from_utf8_lossy(&s[start..]).into_owned()
    }
}

impl Drop for AdapterHost {
    fn drop(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            kill_tree(self.child.id());
            let _ = self.child.wait();
        }
    }
}

fn parse_incoming(line: &str) -> Option<Incoming> {
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    if let Some(id) = v.get("id").and_then(|i| i.as_u64()) {
        if v.get("method").is_none() {
            let error = v
                .get("error")
                .cloned()
                .and_then(|e| serde_json::from_value(e).ok());
            return Some(Incoming::Response {
                id,
                result: v.get("result").cloned(),
                error,
            });
        }
    }
    let method = v.get("method")?.as_str()?.to_string();
    Some(Incoming::Notification {
        method,
        params: v.get("params").cloned().unwrap_or(Value::Null),
    })
}

/// Adapter claim → protocol `AdapterStatus` helper for callers that only need a label.
pub fn status_label(s: AdapterStatus) -> &'static str {
    match s {
        AdapterStatus::Completed => "completed",
        AdapterStatus::GaveUp => "gave_up",
        AdapterStatus::Error => "error",
    }
}
