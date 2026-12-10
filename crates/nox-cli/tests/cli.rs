//! CLI tests: init output, --json JSON-Lines, exit codes, nox status "no run". (NOX spec 2.9 + Phase 1.)

fn nox() -> std::process::Command {
    std::process::Command::new(env!("CARGO_BIN_EXE_nox"))
}

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("nox-cli-{}-{}", name, std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn version_and_no_run_status() {
    let dir = scratch("ver");
    // status on empty project -> "no run", exit 0
    let out = nox()
        .args(["--project", dir.to_str().unwrap(), "status"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("no run"));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn doctor_fails_on_a_nox_toml_that_does_not_load() {
    let dir = scratch("doctor-cfg");
    std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&dir)
        .status()
        .unwrap();
    let p = dir.to_str().unwrap();
    assert!(nox()
        .args(["--project", p, "init"])
        .output()
        .unwrap()
        .status
        .success());
    let doctor = |json: bool| {
        let mut args = vec!["--project", p, "doctor"];
        if json {
            args.insert(2, "--json");
        }
        nox().args(&args).output().unwrap()
    };
    let config_row = |out: &std::process::Output| {
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        v["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == "config")
            .cloned()
            .unwrap()
    };
    assert_eq!(config_row(&doctor(true))["status"], "PASS");
    std::fs::write(dir.join("nox.toml"), "[parallel\nmax_parallel_agents = 2\n").unwrap();
    let out = doctor(true);
    let row = config_row(&out);
    assert_eq!(row["status"], "FAIL", "{row}");
    assert!(!out.status.success());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn init_creates_structure_and_gitignore() {
    let dir = scratch("init");
    // make it a git repo
    std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&dir)
        .status()
        .unwrap();
    let out = nox()
        .args(["--project", dir.to_str().unwrap(), "init"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(dir.join(".nox").join("nox.db").exists());
    assert!(dir.join("nox.toml").exists());
    assert!(dir.join(".nox").join("artifacts").is_dir());
    let gi = std::fs::read_to_string(dir.join(".gitignore")).unwrap_or_default();
    assert!(gi.contains(".nox/"));
    // nox.toml is not overwritten on re-init
    std::fs::write(dir.join("nox.toml"), "[limits]\nmax_tasks = 7\n").unwrap();
    let out2 = nox()
        .args(["--project", dir.to_str().unwrap(), "init"])
        .output()
        .unwrap();
    assert!(out2.status.success());
    assert!(std::fs::read_to_string(dir.join("nox.toml"))
        .unwrap()
        .contains("max_tasks = 7"));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn init_fails_when_git_init_fails() {
    let dir = scratch("init-badgit");
    // a `.git` file that is not a gitfile: rev-parse says "not a repo", and `git init` exits 128
    std::fs::write(dir.join(".git"), "garbage\n").unwrap();
    let out = nox()
        .args([
            "--project",
            dir.to_str().unwrap(),
            "--json",
            "init",
            "--git-init",
        ])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(!out.status.success(), "{stdout}");
    assert!(stdout.contains("GIT_INIT"), "{stdout}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn json_output_is_json_lines_no_human_text() {
    let dir = scratch("json");
    std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&dir)
        .status()
        .unwrap();
    let out = nox()
        .args(["--project", dir.to_str().unwrap(), "--json", "init"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    for line in stdout.lines() {
        let v: serde_json::Value = serde_json::from_str(line).expect("each line is JSON");
        assert!(v.get("type").is_some(), "each JSON line has `type`: {line}");
    }
    // status --json too
    let out = nox()
        .args(["--project", dir.to_str().unwrap(), "--json", "status"])
        .output()
        .unwrap();
    let v: serde_json::Value =
        serde_json::from_str(String::from_utf8_lossy(&out.stdout).trim()).unwrap();
    assert_eq!(v["type"], "status");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn not_git_repo_validation_exit_3() {
    let dir = scratch("notgit");
    let out = nox()
        .args(["--project", dir.to_str().unwrap(), "init"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(3), "validation failed exit 3");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn run_commands_without_a_run_are_usage_errors() {
    let dir = scratch("norun");
    std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&dir)
        .status()
        .unwrap();
    let p = dir.to_str().unwrap();
    assert!(nox()
        .args(["--project", p, "init"])
        .status()
        .unwrap()
        .success());
    for args in [
        vec!["replay"],
        vec!["explain", "T1"],
        vec!["retry", "T1"],
        vec!["abandon", "T1"],
        vec!["tasks"],
    ] {
        let out = nox()
            .args(["--project", p, "--json"])
            .args(&args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        let v: serde_json::Value =
            serde_json::from_str(String::from_utf8_lossy(&out.stdout).lines().next().unwrap())
                .unwrap();
        assert_eq!(v["code"], "NO_RUN", "{args:?}: {v}");
    }
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_closed_output_pipe_is_not_a_panic() {
    let dir = scratch("epipe");
    let mut child = nox()
        .args(["--project", dir.to_str().unwrap(), "doctor"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // the reader goes away before doctor prints (`nox doctor | true`)
    drop(child.stdout.take());
    let out = child.wait_with_output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!err.contains("panicked"), "{err}");
    assert_ne!(out.status.code(), Some(101), "{err}");
    std::fs::remove_dir_all(&dir).ok();
}
