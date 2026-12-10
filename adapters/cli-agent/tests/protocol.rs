//! `nox-cli-agent` against fake agent CLIs: JSON events → progress/result, error classification,
//! cancel, `--exec` templates. Offline; the fakes are shell scripts, so tests that run one are
//! Unix-only.

use nox_cli_agent::{error_code, expand, retry_after_s, Collected, Profile};
use nox_protocol::rpc_error;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("nox-cli-agent-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("wt")).unwrap();
    std::fs::canonicalize(d).unwrap()
}

#[cfg(unix)]
fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

struct Adapter {
    child: Child,
    stdin: ChildStdin,
    rx: mpsc::Receiver<Value>,
}

impl Adapter {
    fn start(args: &[&str], env: &[(&str, &Path)]) -> Adapter {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_nox-cli-agent"));
        cmd.args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for (k, v) in env {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for l in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Ok(v) = serde_json::from_str(&l) {
                    let _ = tx.send(v);
                }
            }
        });
        Adapter { child, stdin, rx }
    }

    fn send(&mut self, v: Value) {
        writeln!(self.stdin, "{v}").unwrap();
        self.stdin.flush().unwrap();
    }

    /// Messages until the response with `id`; returns (notifications, response).
    fn until(&self, id: u64, secs: u64) -> (Vec<Value>, Value) {
        let mut notes = vec![];
        loop {
            let v = self
                .rx
                .recv_timeout(Duration::from_secs(secs))
                .expect("adapter answered");
            if v["id"] == id {
                return (notes, v);
            }
            notes.push(v);
        }
    }

    fn run(&mut self, workdir: &Path, prompt: &str) {
        self.send(
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocol_version":"1"}}),
        );
        let (_, init) = self.until(1, 10);
        assert_eq!(init["result"]["protocol_version"], "1", "{init}");
        self.send(json!({"jsonrpc":"2.0","id":2,"method":"run_task","params":{
            "task_id":"T1","attempt":1,"candidate":0,"workdir":workdir.display().to_string(),
            "prompt":prompt,"model":{"id":"oc","endpoint":"","api_key_env":""},
            "edit_format":"whole_file","allowed_write_globs":["out/*"],"timeout_s":30}}));
    }
}

impl Drop for Adapter {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(unix)]
const OPENCODE_OK: &str = r#"for a; do last="$a"; done
printf '%s\n' "$*" > "$(dirname "$0")/argv.txt"
mkdir -p out && printf 'done\n' > out/a.txt
echo '{"type":"step_start","part":{}}'
echo 'some non-json noise'
echo '{"type":"tool_use","part":{"tool":"write","state":{"title":"out/a.txt"}}}'
echo '{"type":"text","part":{"text":"Wrote out/a.txt"}}'
echo '{"type":"step_finish","part":{"tokens":{"input":120,"output":30}}}'
echo '{"type":"step_finish","part":{"tokens":{"input":5,"output":2}}}'"#;

#[cfg(unix)]
#[test]
fn opencode_events_become_progress_summary_and_tokens() {
    let d = scratch("ok");
    let fake = script(&d, "opencode", OPENCODE_OK);
    let mut a = Adapter::start(
        &["--profile", "opencode", "--model", "openai/gpt-x"],
        &[
            ("NOX_OPENCODE_BIN", &fake),
            ("NOX_SUBAGENT", Path::new("nox-modular-coder")),
        ],
    );
    a.run(&d.join("wt"), "implement T1");
    let (notes, res) = a.until(2, 20);
    let r = &res["result"];
    assert_eq!(r["status"], "completed", "{res}");
    assert_eq!(r["summary"], "Wrote out/a.txt");
    assert_eq!(r["tokens_in"], 125);
    assert_eq!(r["tokens_out"], 32);
    let msgs: Vec<&str> = notes
        .iter()
        .filter(|n| n["method"] == "progress")
        .map(|n| n["params"]["message"].as_str().unwrap())
        .collect();
    assert!(msgs.contains(&"write out/a.txt"), "{msgs:?}");
    assert!(msgs.contains(&"Wrote out/a.txt"), "{msgs:?}");
    assert!(d.join("wt/out/a.txt").is_file(), "agent ran in the workdir");
    let argv = std::fs::read_to_string(d.join("argv.txt")).unwrap();
    assert_eq!(
        argv.trim(),
        "run --format json --auto -m openai/gpt-x --agent nox-modular-coder implement T1"
    );
}

#[cfg(unix)]
#[test]
fn no_model_and_no_subagent_drop_their_flags() {
    let d = scratch("noflags");
    let fake = script(&d, "opencode", OPENCODE_OK);
    let mut a = Adapter::start(&["--profile", "opencode"], &[("NOX_OPENCODE_BIN", &fake)]);
    a.run(&d.join("wt"), "go");
    let (_, res) = a.until(2, 20);
    assert_eq!(res["result"]["status"], "completed", "{res}");
    let argv = std::fs::read_to_string(d.join("argv.txt")).unwrap();
    assert_eq!(argv.trim(), "run --format json --auto go");
}

#[cfg(unix)]
#[test]
fn expired_credentials_are_agent_env_errors() {
    let d = scratch("auth");
    let fake = script(
        &d,
        "opencode",
        r#"echo '{"type":"step_start","part":{}}'
echo '{"type":"error","error":{"type":"provider.auth","message":"This API key has expired"}}'
exit 1"#,
    );
    let mut a = Adapter::start(&["--profile", "opencode"], &[("NOX_OPENCODE_BIN", &fake)]);
    a.run(&d.join("wt"), "go");
    let (_, res) = a.until(2, 20);
    assert_eq!(res["error"]["code"], rpc_error::AGENT_ENV, "{res}");
    assert!(res["error"]["message"]
        .as_str()
        .unwrap()
        .contains("expired"));
}

#[cfg(unix)]
#[test]
fn rate_limit_on_stderr_is_rate_limited() {
    let d = scratch("rate");
    let fake = script(
        &d,
        "grok",
        "echo 'Error: 429 Too Many Requests' >&2\nexit 2",
    );
    let mut a = Adapter::start(&["--profile", "grok-build"], &[("NOX_GROK_BIN", &fake)]);
    a.run(&d.join("wt"), "go");
    let (_, res) = a.until(2, 20);
    assert_eq!(res["error"]["code"], rpc_error::RATE_LIMITED, "{res}");
}

#[test]
fn missing_agent_binary_is_agent_env() {
    let d = scratch("missing");
    let mut a = Adapter::start(
        &["--profile", "antigravity"],
        &[("NOX_ANTIGRAVITY_BIN", &d.join("no-such-agent"))],
    );
    a.run(&d.join("wt"), "go");
    let (_, res) = a.until(2, 20);
    assert_eq!(res["error"]["code"], rpc_error::AGENT_ENV, "{res}");
}

#[cfg(unix)]
#[test]
fn plain_cli_failure_is_an_error_result_not_an_rpc_error() {
    let d = scratch("plainfail");
    let fake = script(
        &d,
        "grok",
        "echo working\necho 'could not finish' >&2\nexit 3",
    );
    let mut a = Adapter::start(&["--profile", "grok-build"], &[("NOX_GROK_BIN", &fake)]);
    a.run(&d.join("wt"), "go");
    let (notes, res) = a.until(2, 20);
    assert_eq!(res["result"]["status"], "error", "{res}");
    assert_eq!(res["result"]["summary"], "could not finish");
    assert!(notes.iter().any(|n| n["params"]["message"] == "working"));
}

#[cfg(unix)]
#[test]
fn cancel_kills_the_agent_process_group_and_gives_up() {
    let d = scratch("cancel");
    let pidfile = d.join("child.pid");
    let fake = script(
        &d,
        "opencode",
        &format!("sleep 60 &\necho $! > {}\nwait", pidfile.display()),
    );
    let mut a = Adapter::start(&["--profile", "opencode"], &[("NOX_OPENCODE_BIN", &fake)]);
    a.run(&d.join("wt"), "go");
    for _ in 0..100 {
        if pidfile.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let started = std::time::Instant::now();
    a.send(json!({"jsonrpc":"2.0","id":3,"method":"cancel","params":{"task_id":"T1","attempt":1}}));
    let (_, c) = a.until(3, 10);
    assert_eq!(c["result"]["cancelled"], true);
    let (_, res) = a.until(2, 10);
    assert_eq!(res["result"]["status"], "gave_up", "{res}");
    assert!(started.elapsed() < Duration::from_secs(5));
    let pid = std::fs::read_to_string(&pidfile).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let alive = Command::new("kill")
        .args(["-0", pid.trim()])
        .stderr(Stdio::null())
        .status()
        .unwrap()
        .success();
    assert!(!alive, "grandchild survived cancel");
}

#[cfg(unix)]
#[test]
fn exec_template_gets_a_prompt_file_outside_the_workdir() {
    let d = scratch("exec");
    let fake = script(
        &d,
        "mycli",
        r#"printf '%s|%s\n' "$1" "$(cat "$2")" > "$(dirname "$0")/seen.txt"; echo finished"#,
    );
    let tpl = json!([fake.display().to_string(), "{prompt_file}", "{prompt_file}"]).to_string();
    let wt = d.join("wt");
    let mut a = Adapter::start(&["--profile", "custom", "--exec", &tpl], &[]);
    a.run(&wt, "line one\nline two");
    let (_, res) = a.until(2, 20);
    assert_eq!(res["result"]["status"], "completed", "{res}");
    assert_eq!(res["result"]["summary"], "finished");
    let seen = std::fs::read_to_string(d.join("seen.txt")).unwrap();
    let (path, content) = seen.trim_end().split_once('|').unwrap();
    assert!(
        !Path::new(path).starts_with(&wt),
        "prompt file inside worktree: {path}"
    );
    assert!(!Path::new(path).exists(), "prompt file not cleaned up");
    assert_eq!(content, "line one\nline two");
}

#[test]
fn custom_profile_without_exec_is_a_usage_error() {
    let out = Command::new(env!("CARGO_BIN_EXE_nox-cli-agent"))
        .args(["--profile", "custom"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let out = Command::new(env!("CARGO_BIN_EXE_nox-cli-agent"))
        .args(["--profile", "custom", "--exec", "[]"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "empty --exec");
}

#[test]
fn expand_drops_empty_placeholders_with_their_flag() {
    let t: Vec<String> = ["bin", "-m", "{model}", "--agent", "{agent}", "x={prompt}"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    assert_eq!(
        expand(&t, &[("model", ""), ("agent", "a1"), ("prompt", "p")]),
        ["bin", "--agent", "a1", "x=p"]
    );
    // placeholders inside the substituted prompt are left alone
    let t = vec!["bin".to_string(), "{prompt}".to_string()];
    assert_eq!(
        expand(&t, &[("prompt", "f\"{model}: {workdir}\""), ("model", "m")]),
        ["bin", "f\"{model}: {workdir}\""]
    );
}

#[test]
fn error_messages_are_classified() {
    assert_eq!(error_code("This API key has expired"), rpc_error::AGENT_ENV);
    assert_eq!(
        error_code("You exceeded your current quota, please check your plan"),
        rpc_error::AGENT_ENV
    );
    assert_eq!(error_code("credit_balance_exhausted"), rpc_error::AGENT_ENV);
    assert_eq!(error_code("Rate limit reached"), rpc_error::RATE_LIMITED);
    assert_eq!(
        error_code("connect ECONNREFUSED 127.0.0.1:443"),
        rpc_error::MODEL_UNREACHABLE
    );
    assert_eq!(
        error_code("model produced garbage"),
        rpc_error::INTERNAL_ADAPTER_ERROR
    );
}

#[test]
fn opencode_error_event_without_message_still_fails() {
    let mut c = Collected::default();
    c.line(
        Profile::OpenCode,
        r#"{"type":"error","error":{"type":"x"}}"#,
    );
    assert_eq!(c.error.as_deref(), Some("agent error"));
}

#[test]
fn retry_after_parses_common_wordings() {
    assert_eq!(retry_after_s("Retry-After: 30"), Some(30));
    assert_eq!(retry_after_s("please try again in 20 seconds"), Some(20));
    assert_eq!(retry_after_s("retry in 2m"), Some(120));
    assert_eq!(retry_after_s("retry after 1.5s"), Some(2));
    assert_eq!(retry_after_s("nothing here"), None);
    // the unit must follow on the same line
    assert_eq!(
        retry_after_s("429 Too Many Requests\nRetry-After: 30\nmodel: grok-4"),
        Some(30)
    );
    assert_eq!(retry_after_s("retry after 30 more seconds"), Some(30));
    // a later match still counts; dates are not durations; huge values are capped
    assert_eq!(
        retry_after_s("retry after the cooldown (retry after 20s)"),
        Some(20)
    );
    assert_eq!(retry_after_s("retry after 2026-12-10T12:00:00Z"), None);
    assert_eq!(
        retry_after_s("Retry-After: 99999999999999999999"),
        Some(86_400)
    );
}
