use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("nox-cli-test-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn nox(args: &[&str], cwd: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_nox"))
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("run nox")
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn json_lines(text: &str) -> Vec<serde_json::Value> {
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            serde_json::from_str(line).unwrap_or_else(|e| panic!("bad JSON line {line:?}: {e}"))
        })
        .collect()
}

#[test]
fn init_creates_layout_and_is_idempotent() {
    let project = TempDir::new();
    let out = nox(&["init"], project.path());
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = stdout(&out);
    assert!(text.contains("initialized"), "stdout: {text}");
    assert!(
        text.contains("database: created (schema v1)"),
        "stdout: {text}"
    );

    assert!(project.path().join(".nox").join("nox.db").is_file());
    assert!(project.path().join("nox.toml").is_file());
    let gitignore = std::fs::read_to_string(project.path().join(".gitignore")).unwrap();
    assert_eq!(gitignore.matches(".nox/").count(), 1);

    let out = nox(&["init"], project.path());
    assert!(out.status.success());
    assert!(stdout(&out).contains("database: existing (schema v1)"));
    let gitignore = std::fs::read_to_string(project.path().join(".gitignore")).unwrap();
    assert_eq!(gitignore.matches(".nox/").count(), 1);
}

#[test]
fn init_json_is_single_json_object() {
    let project = TempDir::new();
    let out = nox(&["init", "--json"], project.path());
    assert!(out.status.success());
    let values = json_lines(&stdout(&out));
    assert_eq!(values.len(), 1);
    assert_eq!(values[0]["type"], "init");
    assert_eq!(values[0]["nox_toml"], "written");
    assert_eq!(values[0]["database"], "created");
    assert_eq!(values[0]["schema_version"], 1);
    assert_eq!(values[0]["git"]["present"], true);
}

#[test]
fn init_git_init_creates_repository() {
    let project = TempDir::new();
    let out = nox(&["init", "--git-init"], project.path());
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(project.path().join(".git").is_dir());
    assert!(stdout(&out).contains("git repo: yes"));
}

#[test]
fn status_before_init_reports_no_run() {
    let project = TempDir::new();
    let out = nox(&["status"], project.path());
    assert!(out.status.success());
    assert_eq!(stdout(&out).trim(), "no run");

    let out = nox(&["status", "--json"], project.path());
    assert!(out.status.success());
    let values = json_lines(&stdout(&out));
    assert_eq!(values.len(), 1);
    assert_eq!(values[0]["type"], "status");
    assert_eq!(values[0]["run"], serde_json::Value::Null);
}

#[test]
fn status_after_init_reports_no_run() {
    let project = TempDir::new();
    assert!(nox(&["init"], project.path()).status.success());
    let out = nox(&["status", "--json"], project.path());
    assert!(out.status.success());
    let values = json_lines(&stdout(&out));
    assert_eq!(values[0]["run"], serde_json::Value::Null);
}

#[test]
fn unknown_command_is_usage_error() {
    let project = TempDir::new();
    let out = nox(&["frobnicate"], project.path());
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("unknown command"));
}

#[test]
fn unknown_flag_is_usage_error() {
    let project = TempDir::new();
    let out = nox(&["--bogus"], project.path());
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn doctor_json_reports_checks() {
    let project = TempDir::new();
    assert!(Command::new("git")
        .arg("init")
        .arg(project.path())
        .status()
        .unwrap()
        .success());
    assert!(nox(&["init"], project.path()).status.success());

    let out = nox(&["doctor", "--json"], project.path());
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let values = json_lines(&stdout(&out));
    let summary = values.last().unwrap();
    assert_eq!(summary["type"], "doctor");
    assert_eq!(summary["fail"], 0);
    let check_names: Vec<String> = values
        .iter()
        .filter(|v| v["type"] == "check")
        .map(|v| v["name"].as_str().unwrap().to_string())
        .collect();
    for expected in [
        "git",
        "git repo",
        ".nox writable",
        "fts5",
        "free ram",
        "adapter",
    ] {
        assert!(
            check_names.iter().any(|name| name == expected),
            "missing check {expected}: {check_names:?}"
        );
    }
    assert!(values
        .iter()
        .filter(|v| v["type"] == "check")
        .all(|v| matches!(v["status"].as_str(), Some("pass" | "warn" | "fail"))));
}

#[test]
fn doctor_config_error_is_validation_exit_3() {
    let project = TempDir::new();
    std::fs::write(
        project.path().join("nox.toml"),
        "[limits]\nmax_attempts_per_task = 6\ntypo_key = 1\n",
    )
    .unwrap();
    let out = nox(&["doctor"], project.path());
    assert_eq!(out.status.code(), Some(3));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("typo_key"), "stderr: {stderr}");
}

#[test]
fn version_reports_package_version() {
    let project = TempDir::new();
    let out = nox(&["version"], project.path());
    assert!(out.status.success());
    assert_eq!(stdout(&out).trim(), "nox 0.1.0");

    let out = nox(&["version", "--json"], project.path());
    assert!(out.status.success());
    let values = json_lines(&stdout(&out));
    assert_eq!(values[0]["type"], "version");
    assert_eq!(values[0]["version"], "0.1.0");
}
