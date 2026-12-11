//! `mock-adapter`: implements the adapter protocol (NOX spec 2.10), driven by a JSON script.
//! Appendix A.4 (the spec's script format) was not provided; this format is NOX's own (DECISIONS.md).
//!
//! ```json
//! {
//!   "log_file": "/abs/calls.jsonl",          // optional: one line per run_task (start/end ms)
//!   "default": { "status": "completed" },    // step for tasks not listed
//!   "tasks": {
//!     "T1": [ { "delay_ms": 50, "write": { "mini/ops.py": "..." } } ],   // attempt 1, 2, ... (last repeats)
//!     "T3": [ { "crash": true }, { "write": { "a.py": "x" } } ]
//!   }
//! }
//! ```
//! Step keys: `delay_ms`, `progress` (messages sent during the delay), `write` {path: content},
//! `delete` [paths], `symlink` {link: target}, `status` completed|gave_up|error, `summary`,
//! `crash` (exit without answering; `stderr_noise` bytes and the `stderr` line first), `hang` (never answer, ignore cancel), `rpc_error` {code,message,data}, `tokens` (reported in the result).

use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const SCRIPT_ENV: &str = "NOX_MOCK_SCRIPT";

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Script {
    #[serde(default)]
    pub log_file: Option<String>,
    #[serde(default)]
    pub default: Option<Step>,
    #[serde(default)]
    pub tasks: BTreeMap<String, Vec<Step>>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    #[serde(default)]
    pub delay_ms: u64,
    #[serde(default)]
    pub progress: Vec<String>,
    #[serde(default)]
    pub write: BTreeMap<String, String>,
    #[serde(default)]
    pub delete: Vec<String>,
    #[serde(default)]
    pub symlink: BTreeMap<String, String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub crash: bool,
    /// bytes of noise written to stderr before a `crash`
    #[serde(default)]
    pub stderr_noise: usize,
    /// a line written to stderr before a `crash` (e.g. an out-of-memory message)
    #[serde(default)]
    pub stderr: Option<String>,
    #[serde(default)]
    pub hang: bool,
    #[serde(default)]
    pub rpc_error: Option<RpcErr>,
    /// tokens reported in the result
    #[serde(default)]
    pub tokens: u64,
}

#[derive(Clone, Debug, Deserialize)]
pub struct RpcErr {
    pub code: i64,
    pub message: String,
    #[serde(default)]
    pub data: Option<serde_json::Value>,
}

impl Script {
    pub fn load(path: &Path) -> Result<Script, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn step_for(&self, task: &str, attempt: u32) -> Step {
        match self.tasks.get(task) {
            Some(steps) if !steps.is_empty() => {
                let i = (attempt.max(1) as usize - 1).min(steps.len() - 1);
                steps[i].clone()
            }
            _ => self.default.clone().unwrap_or_default(),
        }
    }
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

type Out = Arc<Mutex<std::io::Stdout>>;

fn send(out: &Out, v: Value) {
    let mut o = out.lock().unwrap();
    let _ = writeln!(o, "{v}");
    let _ = o.flush();
}

/// Entry point used by the `mock-adapter` binary. Script from `--script <file>` or `$NOX_MOCK_SCRIPT`.
pub fn main_with_args(args: &[String]) -> i32 {
    let script_path = args
        .windows(2)
        .find(|w| w[0] == "--script")
        .map(|w| PathBuf::from(&w[1]))
        .or_else(|| std::env::var(SCRIPT_ENV).ok().map(PathBuf::from));
    let script = match script_path {
        Some(p) => match Script::load(&p) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("mock-adapter: {e}");
                return 2;
            }
        },
        None => Script::default(),
    };
    let out: Out = Arc::new(Mutex::new(std::io::stdout()));
    let cancel = Arc::new(AtomicBool::new(false));
    let (done_tx, done_rx) = mpsc::channel::<()>();
    let mut worker: Option<std::thread::JoinHandle<()>> = None;

    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let Ok(req) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let id = req.get("id").cloned().unwrap_or(Value::Null);
        let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or(Value::Null);
        match method {
            "initialize" => send(
                &out,
                json!({"jsonrpc":"2.0","id":id,"result":{
                    "protocol_version":"1","name":"mock","version":env!("CARGO_PKG_VERSION"),
                    "capabilities":{"cancel":true,"streaming_progress":true,"models":["*"],
                                    "edit_formats":["whole_file","search_replace","unified_diff"]}}}),
            ),
            "run_task" => {
                let task = params["task_id"].as_str().unwrap_or("").to_string();
                let attempt = params["attempt"].as_u64().unwrap_or(1) as u32;
                let step = script.step_for(&task, attempt);
                let out2 = out.clone();
                let cancel2 = cancel.clone();
                let log = script.log_file.clone();
                let done = done_tx.clone();
                worker = Some(std::thread::spawn(move || {
                    run_task(&out2, id, &params, &step, &cancel2, log.as_deref());
                    let _ = done.send(());
                }));
            }
            "cancel" => {
                cancel.store(true, Ordering::SeqCst);
                send(
                    &out,
                    json!({"jsonrpc":"2.0","id":id,"result":{"cancelled":true}}),
                );
            }
            "shutdown" => {
                send(&out, json!({"jsonrpc":"2.0","id":id,"result":null}));
                break;
            }
            _ => send(
                &out,
                json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"method not found"}}),
            ),
        }
    }
    // stdin closed: let an in-flight run finish only if it already completed
    if worker.is_some() {
        let _ = done_rx.recv_timeout(Duration::from_millis(10));
    }
    0
}

fn run_task(
    out: &Out,
    id: Value,
    params: &Value,
    step: &Step,
    cancel: &AtomicBool,
    log_file: Option<&str>,
) {
    let start = now_ms();
    let task = params["task_id"].as_str().unwrap_or("");
    let attempt = params["attempt"].as_u64().unwrap_or(1);
    let workdir = PathBuf::from(params["workdir"].as_str().unwrap_or("."));
    let progress = |msg: &str| {
        send(
            out,
            json!({"jsonrpc":"2.0","method":"progress","params":{
                "task_id":task,"attempt":attempt,"candidate":params["candidate"],"message":msg}}),
        )
    };

    // the delay is split into slices so progress heartbeats and cancel are honoured
    let slices = step.progress.len().max(1) as u64;
    let deadline = Instant::now() + Duration::from_millis(step.delay_ms);
    for i in 0..slices {
        if let Some(m) = step.progress.get(i as usize) {
            progress(m);
        }
        let slice_end = Instant::now() + Duration::from_millis(step.delay_ms / slices);
        while Instant::now() < slice_end.min(deadline) {
            if cancel.load(Ordering::SeqCst) && !step.hang {
                log_call(log_file, task, attempt, start, "cancelled");
                send(
                    out,
                    json!({"jsonrpc":"2.0","id":id,"result":{"status":"gave_up",
                        "summary":"cancelled","tokens_in":0,"tokens_out":0}}),
                );
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    if step.hang {
        log_call(log_file, task, attempt, start, "hang");
        loop {
            std::thread::sleep(Duration::from_secs(3600));
        }
    }
    for (rel, content) in &step.write {
        let p = workdir.join(rel);
        if let Some(parent) = p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(&p, content);
    }
    for rel in &step.delete {
        let _ = std::fs::remove_file(workdir.join(rel));
    }
    #[cfg(unix)]
    for (link, target) in &step.symlink {
        let _ = std::os::unix::fs::symlink(target, workdir.join(link));
    }
    if step.crash {
        log_call(log_file, task, attempt, start, "crash");
        let line = "mock-adapter: noise noise noise noise noise noise noise noise noise noise";
        for _ in 0..step.stderr_noise.div_ceil(line.len() + 1) {
            eprintln!("{line}");
        }
        if let Some(line) = &step.stderr {
            eprintln!("{line}");
        }
        eprintln!("mock-adapter: scripted crash for {task} attempt {attempt}");
        std::process::exit(3);
    }
    log_call(log_file, task, attempt, start, "done");
    if let Some(e) = &step.rpc_error {
        send(
            out,
            json!({"jsonrpc":"2.0","id":id,"error":{"code":e.code,"message":e.message,"data":e.data}}),
        );
        return;
    }
    send(
        out,
        json!({"jsonrpc":"2.0","id":id,"result":{
            "status": step.status.clone().unwrap_or_else(|| "completed".into()),
            "summary": step.summary.clone().unwrap_or_else(|| format!("mock edited {} file(s)", step.write.len())),
            "tokens_in":step.tokens,"tokens_out":0}}),
    );
}

fn log_call(log_file: Option<&str>, task: &str, attempt: u64, start: u128, outcome: &str) {
    let Some(path) = log_file else { return };
    let line = json!({"task":task,"attempt":attempt,"start_ms":start as u64,"end_ms":now_ms() as u64,"outcome":outcome});
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        // one write(2) per line: O_APPEND keeps concurrent adapters' lines whole
        let _ = f.write_all(format!("{line}\n").as_bytes());
    }
}

/// One `log_file` line.
#[derive(Clone, Debug, Deserialize)]
pub struct CallLog {
    pub task: String,
    pub attempt: u64,
    pub start_ms: u64,
    pub end_ms: u64,
    pub outcome: String,
}

pub fn read_call_log(path: &Path) -> Vec<CallLog> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

/// Maximum number of overlapping `[start, end)` intervals in the log.
pub fn max_concurrency(calls: &[CallLog]) -> usize {
    let mut points: Vec<(u64, i32)> = Vec::new();
    for c in calls {
        points.push((c.start_ms, 1));
        points.push((c.end_ms, -1));
    }
    points.sort_by_key(|&(t, d)| (t, d));
    let (mut cur, mut best) = (0i32, 0i32);
    for (_, d) in points {
        cur += d;
        best = best.max(cur);
    }
    best as usize
}
