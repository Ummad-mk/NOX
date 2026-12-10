//! `nox-cli-agent`: speaks the NOX adapter protocol (line-delimited JSON-RPC on stdin/stdout) and
//! runs one coding-agent CLI per `run_task` inside the attempt worktree.
//!
//! Profiles build the agent command line:
//! - `opencode`: `opencode run --format json --auto [-m <model>] [--agent <subagent>] <prompt>`;
//!   its JSON events give progress, the final text and token counts.
//! - `grok-build`, `antigravity`: plain CLIs whose output is passed through as progress. Their
//!   command lines are unverified defaults (see OPEN_QUESTIONS) and can be replaced with `--exec`.
//! - `custom`: `--exec` is required.
//!
//! `--exec '<json array>'` replaces the command line of any profile. Placeholders: `{prompt}`,
//! `{prompt_file}`, `{model}`, `{agent}`, `{workdir}`; an element that is only a placeholder with
//! an empty value is dropped together with a directly preceding `--flag`.
//!
//! NOX decides the outcome from the diff and the checks, so the result status is informational.
//! Failures the agent cannot recover from (missing binary, expired key, exhausted quota) are
//! returned as JSON-RPC error `AGENT_ENV` (NOX: ENV, needs a human); rate limits as
//! `RATE_LIMITED` and unreachable providers as `MODEL_UNREACHABLE` (NOX: INFRA, free retry).

use nox_protocol::rpc_error;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    OpenCode,
    Antigravity,
    GrokBuild,
    Custom,
}

impl Profile {
    pub fn parse(s: &str) -> Option<Profile> {
        match s {
            "opencode" => Some(Profile::OpenCode),
            "antigravity" => Some(Profile::Antigravity),
            "grok-build" => Some(Profile::GrokBuild),
            "custom" => Some(Profile::Custom),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Profile::OpenCode => "opencode",
            Profile::Antigravity => "antigravity",
            Profile::GrokBuild => "grok-build",
            Profile::Custom => "custom",
        }
    }

    /// The agent binary, overridable per profile (`NOX_OPENCODE_BIN`, ...).
    pub fn binary(self) -> String {
        let (var, default) = match self {
            Profile::OpenCode => ("NOX_OPENCODE_BIN", "opencode"),
            Profile::Antigravity => ("NOX_ANTIGRAVITY_BIN", "antigravity"),
            Profile::GrokBuild => ("NOX_GROK_BIN", "grok"),
            Profile::Custom => ("", ""),
        };
        std::env::var(var).unwrap_or_else(|_| default.to_string())
    }

    /// Default command template (see the module docs for placeholders).
    pub fn template(self) -> Vec<String> {
        let bin = self.binary();
        let t: Vec<&str> = match self {
            Profile::OpenCode => vec![
                "run", "--format", "json", "--auto", "-m", "{model}", "--agent", "{agent}",
                "{prompt}",
            ],
            Profile::GrokBuild => vec!["--prompt", "{prompt}", "--model", "{model}"],
            Profile::Antigravity => vec!["--prompt-file", "{prompt_file}", "--model", "{model}"],
            Profile::Custom => vec![],
        };
        let mut v = vec![bin];
        v.extend(t.into_iter().map(String::from));
        v
    }
}

#[derive(Clone, Debug)]
pub struct Opts {
    pub profile: Profile,
    pub model: String,
    pub exec: Option<Vec<String>>,
}

impl Opts {
    pub fn parse(args: &[String]) -> Result<Opts, String> {
        let get = |k: &str| args.windows(2).find(|w| w[0] == k).map(|w| w[1].clone());
        let profile = get("--profile").unwrap_or_else(|| "opencode".into());
        let profile =
            Profile::parse(&profile).ok_or_else(|| format!("unknown profile `{profile}`"))?;
        let exec = match get("--exec") {
            Some(j) => Some(
                serde_json::from_str::<Vec<String>>(&j)
                    .map_err(|e| format!("--exec must be a JSON array of strings: {e}"))?,
            ),
            None => None,
        };
        if exec.as_ref().is_some_and(|e| e.is_empty()) {
            return Err("--exec must name a program".into());
        }
        if profile == Profile::Custom && exec.is_none() {
            return Err("profile `custom` needs --exec '<json array>'".into());
        }
        Ok(Opts {
            profile,
            model: get("--model").unwrap_or_default(),
            exec,
        })
    }
}

/// Substitute placeholders; drop empty placeholder elements and a `--flag` right before them.
pub fn expand(template: &[String], vars: &[(&str, &str)]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in template {
        let only_placeholder = vars.iter().find(|(k, _)| t == &format!("{{{k}}}"));
        if let Some((_, v)) = only_placeholder {
            if v.is_empty() {
                if out.last().map(|l| l.starts_with('-')).unwrap_or(false) && out.len() > 1 {
                    out.pop();
                }
            } else {
                // as-is: a prompt that contains `{model}` (e.g. Python f-strings) stays intact
                out.push(v.to_string());
            }
            continue;
        }
        let mut s = t.clone();
        for (k, v) in vars {
            s = s.replace(&format!("{{{k}}}"), v);
        }
        out.push(s);
    }
    out
}

/// What the agent printed, folded into a result.
#[derive(Debug, Default, Clone)]
pub struct Collected {
    pub last_text: String,
    pub error: Option<String>,
    pub tokens_in: u64,
    pub tokens_out: u64,
    pub tail: Vec<String>,
}

impl Collected {
    /// Fold one stdout line; returns a progress message worth showing, if any.
    pub fn line(&mut self, profile: Profile, line: &str) -> Option<String> {
        self.tail.push(line.to_string());
        if self.tail.len() > 40 {
            self.tail.remove(0);
        }
        if profile != Profile::OpenCode {
            let l = line.trim();
            return (!l.is_empty()).then(|| clip(l, 200));
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            let l = line.trim();
            return (!l.is_empty()).then(|| clip(l, 200));
        };
        let part = &v["part"];
        match v["type"].as_str().unwrap_or("") {
            "text" => {
                let t = part["text"].as_str().unwrap_or("").trim().to_string();
                if !t.is_empty() {
                    self.last_text = t.clone();
                    return Some(clip(&t, 200));
                }
                None
            }
            "tool_use" => {
                let tool = part["tool"].as_str().unwrap_or("tool");
                let title = part["state"]["title"]
                    .as_str()
                    .or_else(|| part["state"]["input"]["filePath"].as_str())
                    .unwrap_or("");
                Some(clip(&format!("{tool} {title}"), 200))
            }
            "step_finish" => {
                self.tokens_in += part["tokens"]["input"].as_u64().unwrap_or(0);
                self.tokens_out += part["tokens"]["output"].as_u64().unwrap_or(0);
                None
            }
            "error" => {
                let msg = v["error"]["message"]
                    .as_str()
                    .or_else(|| v["error"]["data"]["message"].as_str())
                    .unwrap_or("agent error")
                    .to_string();
                self.error = Some(msg.clone());
                Some(clip(&format!("error: {msg}"), 200))
            }
            _ => None,
        }
    }
}

fn clip(s: &str, n: usize) -> String {
    let s = s.lines().next().unwrap_or("");
    if s.len() <= n {
        return s.to_string();
    }
    let mut end = n;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}

/// Seconds a rate-limited provider asked to wait: "Retry-After: 30", "retry after 30s",
/// "try again in 20 seconds", "retry in 2m", "please retry in 1.5s".
/// Capped at one day: a reset timestamp read as seconds must not hold an endpoint for decades.
pub fn retry_after_s(msg: &str) -> Option<u64> {
    let m = msg.to_lowercase();
    for key in ["retry-after", "retry after", "try again in", "retry in"] {
        for (i, _) in m.match_indices(key) {
            let rest = m[i + key.len()..].trim_start_matches([':', ' ', '"', '=']);
            let num: String = rest
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            let Ok(n) = num.parse::<f64>() else { continue };
            let after = &rest[num.len()..];
            if after.starts_with(['-', ':']) {
                continue; // a date or a clock time, not a duration
            }
            // the unit is the word right after the number, on the same line
            let unit: String = after
                .trim_start_matches([' ', '\t'])
                .chars()
                .take_while(|c| c.is_ascii_alphabetic())
                .collect();
            let secs = match unit.as_str() {
                "ms" | "msec" | "millisecond" | "milliseconds" => n / 1000.0,
                "m" | "min" | "mins" | "minute" | "minutes" => n * 60.0,
                "h" | "hr" | "hrs" | "hour" | "hours" => n * 3600.0,
                _ => n,
            };
            return Some(secs.ceil().clamp(1.0, 86_400.0) as u64);
        }
    }
    None
}

/// JSON-RPC error code for an agent failure message.
pub fn error_code(msg: &str) -> i64 {
    let m = msg.to_lowercase();
    let env = [
        "api key has expired",
        "invalid api key",
        "api key not valid",
        "unauthorized",
        "authentication",
        "not logged in",
        "login required",
        "exceeded your current quota",
        "insufficient_quota",
        "credit_balance_exhausted",
        "no credits",
        "billing",
        "command not found",
        "no such file or directory",
    ];
    let rate = [
        "rate limit",
        "rate_limit",
        "too many requests",
        "429",
        "overloaded",
    ];
    let net = [
        "econnrefused",
        "enotfound",
        "network",
        "connection refused",
        "timed out",
        "503",
        "502",
    ];
    if env.iter().any(|p| m.contains(p)) {
        rpc_error::AGENT_ENV
    } else if rate.iter().any(|p| m.contains(p)) {
        rpc_error::RATE_LIMITED
    } else if net.iter().any(|p| m.contains(p)) {
        rpc_error::MODEL_UNREACHABLE
    } else {
        rpc_error::INTERNAL_ADAPTER_ERROR
    }
}

type Out = Arc<Mutex<std::io::Stdout>>;

fn send(out: &Out, v: Value) {
    let mut o = out.lock().unwrap_or_else(|e| e.into_inner());
    let _ = writeln!(o, "{v}");
    let _ = o.flush();
}

/// Stop the agent and everything it started. Unix: signal its process group (SIGTERM, or
/// SIGKILL when `force`). Windows has no group signals, so `taskkill /T /F` kills the tree
/// either way (F7).
fn kill_group(pgid: i32, force: bool) {
    if pgid <= 0 {
        return;
    }
    #[cfg(unix)]
    unsafe {
        libc::kill(-pgid, if force { libc::SIGKILL } else { libc::SIGTERM });
    }
    #[cfg(windows)]
    {
        let _ = force;
        let _ = nox_protocol::spawn::quiet_status(Command::new("taskkill").args([
            "/PID",
            &pgid.to_string(),
            "/T",
            "/F",
        ]));
    }
}

/// Run one task: spawn the agent CLI in `workdir`, stream progress, answer `id`.
fn run_task(
    opts: &Opts,
    out: &Out,
    id: Value,
    params: &Value,
    cancel: &AtomicBool,
    pgid: &AtomicI32,
) {
    let task = params["task_id"].as_str().unwrap_or("");
    let attempt = params["attempt"].as_u64().unwrap_or(1);
    let workdir = params["workdir"].as_str().unwrap_or(".");
    let prompt = params["prompt"].as_str().unwrap_or("");
    // `params.model.id` is the NOX backend id, not a provider model name
    let model = opts.model.clone();
    let agent = std::env::var("NOX_SUBAGENT").unwrap_or_default();
    let prompt_file = std::env::temp_dir().join(format!(
        "nox-cli-agent-{}-{task}-a{attempt}.md",
        std::process::id()
    ));
    let _ = std::fs::write(&prompt_file, prompt);
    let pf = prompt_file.display().to_string();
    let template = opts.exec.clone().unwrap_or_else(|| opts.profile.template());
    let argv = expand(
        &template,
        &[
            ("prompt", prompt),
            ("prompt_file", &pf),
            ("model", &model),
            ("agent", &agent),
            ("workdir", workdir),
        ],
    );
    let progress = |msg: &str| {
        send(
            out,
            json!({"jsonrpc":"2.0","method":"progress","params":{
                "task_id":task,"attempt":attempt,"candidate":params["candidate"],"message":msg}}),
        )
    };
    let fail = |code: i64, msg: &str| {
        let mut error = json!({"code":code,"message":clip(msg, 500)});
        if code == rpc_error::RATE_LIMITED {
            if let Some(s) = retry_after_s(msg) {
                error["data"] = json!({ "retry_after_s": s });
            }
        }
        send(out, json!({"jsonrpc":"2.0","id":id,"error":error}))
    };
    // `["{agent}"]` with no subagent expands to nothing
    if argv.is_empty() {
        let _ = std::fs::remove_file(&prompt_file);
        return fail(
            rpc_error::INTERNAL_ADAPTER_ERROR,
            "the command line expanded to nothing",
        );
    }
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..])
        .current_dir(workdir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = std::fs::remove_file(&prompt_file);
            let code = if e.kind() == std::io::ErrorKind::NotFound {
                rpc_error::AGENT_ENV
            } else {
                rpc_error::INTERNAL_ADAPTER_ERROR
            };
            return fail(code, &format!("{}: {e}", argv[0]));
        }
    };
    pgid.store(child.id() as i32, Ordering::SeqCst);
    let stderr = child.stderr.take().expect("piped stderr");
    let err_tail = Arc::new(Mutex::new(Vec::<String>::new()));
    let err_tail2 = err_tail.clone();
    let err_reader = std::thread::spawn(move || {
        for l in BufReader::new(stderr).lines().map_while(Result::ok) {
            let mut t = err_tail2.lock().unwrap_or_else(|e| e.into_inner());
            t.push(l);
            if t.len() > 40 {
                t.remove(0);
            }
        }
    });
    let mut col = Collected::default();
    let stdout = child.stdout.take().expect("piped stdout");
    for l in BufReader::new(stdout).lines().map_while(Result::ok) {
        if let Some(p) = col.line(opts.profile, &l) {
            progress(&p);
        }
    }
    let status = child.wait();
    pgid.store(0, Ordering::SeqCst);
    let _ = err_reader.join();
    let _ = std::fs::remove_file(&prompt_file);
    let stderr_text = err_tail.lock().map(|t| t.join("\n")).unwrap_or_default();
    if cancel.load(Ordering::SeqCst) {
        return send(
            out,
            json!({"jsonrpc":"2.0","id":id,"result":{"status":"gave_up","summary":"cancelled",
                "tokens_in":col.tokens_in,"tokens_out":col.tokens_out}}),
        );
    }
    let ok = status.as_ref().map(|s| s.success()).unwrap_or(false);
    if let Some(e) = &col.error {
        return fail(error_code(e), e);
    }
    if !ok {
        let text = if stderr_text.trim().is_empty() {
            col.tail.join("\n")
        } else {
            stderr_text
        };
        let code = error_code(&text);
        if code != rpc_error::INTERNAL_ADAPTER_ERROR {
            return fail(code, text.trim());
        }
        return send(
            out,
            json!({"jsonrpc":"2.0","id":id,"result":{"status":"error",
                "summary":clip(text.trim().lines().last().unwrap_or("agent failed"), 500),
                "tokens_in":col.tokens_in,"tokens_out":col.tokens_out}}),
        );
    }
    let summary = if col.last_text.is_empty() {
        col.tail.last().cloned().unwrap_or_default()
    } else {
        col.last_text.clone()
    };
    send(
        out,
        json!({"jsonrpc":"2.0","id":id,"result":{"status":"completed","summary":clip(&summary, 500),
            "tokens_in":col.tokens_in,"tokens_out":col.tokens_out}}),
    );
}

/// The adapter main loop. Returns the process exit code.
pub fn main_with_args(args: &[String]) -> i32 {
    let opts = match Opts::parse(args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("nox-cli-agent: {e}");
            return 2;
        }
    };
    let out: Out = Arc::new(Mutex::new(std::io::stdout()));
    let cancel = Arc::new(AtomicBool::new(false));
    let pgid = Arc::new(AtomicI32::new(0));
    let mut worker: Option<std::thread::JoinHandle<()>> = None;
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let Ok(req) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let id = req.get("id").cloned().unwrap_or(Value::Null);
        let params = req.get("params").cloned().unwrap_or(Value::Null);
        match req["method"].as_str().unwrap_or("") {
            "initialize" => send(
                &out,
                json!({"jsonrpc":"2.0","id":id,"result":{
                    "protocol_version":nox_protocol::PROTOCOL_VERSION,
                    "name":format!("cli-agent/{}", opts.profile.name()),
                    "version":env!("CARGO_PKG_VERSION"),
                    "capabilities":{"cancel":true,"streaming_progress":opts.profile == Profile::OpenCode,
                        "models":["*"],"edit_formats":["whole_file"]}}}),
            ),
            "run_task" => {
                cancel.store(false, Ordering::SeqCst);
                let (o, out2, c, p) = (opts.clone(), out.clone(), cancel.clone(), pgid.clone());
                worker = Some(std::thread::spawn(move || {
                    run_task(&o, &out2, id, &params, &c, &p)
                }));
            }
            "cancel" => {
                cancel.store(true, Ordering::SeqCst);
                let g = pgid.load(Ordering::SeqCst);
                kill_group(g, false);
                let pg = pgid.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(2));
                    kill_group(pg.load(Ordering::SeqCst), true);
                });
                send(
                    &out,
                    json!({"jsonrpc":"2.0","id":id,"result":{"cancelled":true}}),
                );
            }
            "shutdown" => {
                kill_group(pgid.load(Ordering::SeqCst), true);
                send(&out, json!({"jsonrpc":"2.0","id":id,"result":null}));
                break;
            }
            _ => send(
                &out,
                json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"method not found"}}),
            ),
        }
    }
    // stdin closed without `shutdown` (NOX was killed): the agent runs in its own process group,
    // so nothing else would stop it from editing the worktree
    kill_group(pgid.load(Ordering::SeqCst), true);
    if let Some(w) = worker {
        let deadline = Instant::now() + Duration::from_millis(100);
        while !w.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    0
}
