//! Phase 3 end-to-end (NOX spec Phase 3 tests + Definition of Done), offline, on a copy of `py-mini`:
//! canned design + plan replies → accepted plan + committed integration branch; dry-run golden;
//! user's branch/working tree untouched; repair loops; reject note; idempotent re-reply;
//! scaffold conflict; crash between provisioning steps resumes without duplicates.
//!
//! Regenerate the golden file with `NOX_UPDATE_GOLDEN=1 cargo test -p nox-cli --test phase3`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const GOAL: &str = "add subtract, multiply and mean helpers";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixture(name: &str) -> PathBuf {
    repo_root().join("tests/fixtures/phase3").join(name)
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name();
        if name == "__pycache__" || name == ".pytest_cache" {
            continue;
        }
        let dest = to.join(&name);
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &dest);
        } else {
            std::fs::copy(entry.path(), dest).unwrap();
        }
    }
}

/// Fresh git repo with py-mini committed on `main` and `nox init` done and committed (tree clean).
fn setup(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nox-p3-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    copy_tree(&repo_root().join("tests/fixtures/py-mini"), &dir);
    let dir = std::fs::canonicalize(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    git(&dir, &["config", "user.name", "User"]);
    git(&dir, &["config", "user.email", "user@example.com"]);
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "py-mini"]);
    let o = nox(&dir, &["init"]);
    assert!(o.status.success(), "{}", stderr(&o));
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "nox init"]);
    dir
}

fn nox(dir: &Path, args: &[&str]) -> Output {
    nox_env(dir, args, None)
}

fn nox_env(dir: &Path, args: &[&str], fault: Option<&str>) -> Output {
    let mut c = Command::new(env!("CARGO_BIN_EXE_nox"));
    c.arg("--project").arg(dir).args(args);
    c.env_remove("NOX_FAULT_EXIT_AFTER");
    if let Some(f) = fault {
        c.env("NOX_FAULT_EXIT_AFTER", f);
    }
    c.output().unwrap()
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).to_string()
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).to_string()
}

fn code(o: &Output) -> i32 {
    o.status.code().unwrap_or(-1)
}

fn reply(dir: &Path, name: &str) -> Output {
    nox(dir, &["plan", "--reply", fixture(name).to_str().unwrap()])
}

fn expect(o: &Output, want: i32) {
    assert_eq!(
        code(o),
        want,
        "stdout:\n{}\nstderr:\n{}",
        stdout(o),
        stderr(o)
    );
}

/// The user's branch, HEAD and every working-tree file outside `.git`/`.nox`.
fn user_snapshot(dir: &Path) -> (String, String, String, BTreeMap<String, Vec<u8>>) {
    fn walk(base: &Path, cur: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for e in std::fs::read_dir(cur).unwrap() {
            let e = e.unwrap();
            let p = e.path();
            let rel = p.strip_prefix(base).unwrap().to_string_lossy().to_string();
            if rel == ".git" || rel == ".nox" {
                continue;
            }
            if e.file_type().unwrap().is_dir() {
                walk(base, &p, out);
            } else {
                out.insert(rel, std::fs::read(&p).unwrap());
            }
        }
    }
    let mut files = BTreeMap::new();
    walk(dir, dir, &mut files);
    (
        git(dir, &["symbolic-ref", "HEAD"]),
        git(dir, &["rev-parse", "HEAD"]),
        git(dir, &["status", "--porcelain"]),
        files,
    )
}

fn event_counts(dir: &Path) -> BTreeMap<String, i64> {
    let c = rusqlite::Connection::open_with_flags(
        dir.join(".nox/nox.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let mut stmt = c
        .prepare("SELECT kind, COUNT(*) FROM events WHERE run_id=1 GROUP BY kind")
        .unwrap();
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
        .unwrap();
    rows.map(|r| r.unwrap()).collect()
}

fn status_json(dir: &Path) -> serde_json::Value {
    let o = nox(dir, &["--json", "status"]);
    serde_json::from_str(stdout(&o).trim()).unwrap()
}

/// plan → design reply → approve → plan reply.
fn run_to_accepted(dir: &Path) {
    expect(&nox(dir, &["plan", GOAL]), 5);
    expect(&reply(dir, "design_reply.md"), 5);
    expect(&nox(dir, &["approve", "--yes"]), 5);
    expect(&reply(dir, "plan_reply.md"), 0);
}

#[test]
fn canned_replies_give_accepted_plan_and_integration_branch() {
    let dir = setup("happy");
    let before = user_snapshot(&dir);
    let base = before.1.clone();

    let o = nox(&dir, &["plan", GOAL]);
    expect(&o, 5);
    assert!(stdout(&o).contains(
        "Paste this file's content into your AI chat, then run: `nox plan --reply <file>`"
    ));
    let prompt = std::fs::read_to_string(dir.join(".nox/prompts/R1-design-1.md")).unwrap();
    assert!(prompt.contains("<project_state>"));
    assert!(prompt.contains(&format!("goal: {GOAL}")));
    assert!(prompt.contains("mini/core.py"));
    assert!(prompt.contains("languages: python"));
    assert!(prompt.contains("manifests: pyproject.toml"));
    assert!(prompt.contains("\"title\": \"Design\""), "schema embedded");

    expect(&reply(&dir, "design_reply.md"), 5);
    assert_eq!(status_json(&dir)["status"], "awaiting_design_approval");

    let o = nox(&dir, &["approve", "--yes"]);
    expect(&o, 5);
    let text = stdout(&o);
    for needle in [
        "Summary: Add subtract/multiply",
        "C1 function subtract (mini/ops.py): def subtract(a: int, b: int) -> int",
        "naming: snake_case functions",
        "A1: pytest -q",
        "Scaffold: 2 stub file(s), 2 test file(s)",
        "integration branch nox/R1/integration",
    ] {
        assert!(text.contains(needle), "missing `{needle}` in:\n{text}");
    }
    let decompose = std::fs::read_to_string(dir.join(".nox/prompts/R1-decompose-1.md")).unwrap();
    assert!(decompose.contains("<design>") && decompose.contains("\"C3\""));
    assert!(decompose.contains("max_tasks: 400"));
    assert!(decompose.contains("\"title\": \"Plan\""));

    let o = reply(&dir, "plan_reply.md");
    expect(&o, 0);
    assert!(stdout(&o).contains("plan accepted: 3 task(s) in 2 group(s)"));

    // accepted plan in the DB
    assert_eq!(status_json(&dir)["status"], "running");
    let counts = event_counts(&dir);
    assert_eq!(counts["PlanAccepted"], 1);
    assert_eq!(counts["TaskCreated"], 3);
    let db = rusqlite::Connection::open(dir.join(".nox/nox.db")).unwrap();
    let tasks: i64 = db
        .query_row("SELECT COUNT(*) FROM tasks WHERE run_id=1", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(tasks, 3);
    let edges: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM task_edges WHERE run_id=1 AND task_id='T3' AND kind='depends_on'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(edges, 2);

    // committed integration branch: one scaffold commit on top of the user's HEAD
    let branch = "nox/R1/integration";
    assert_eq!(git(&dir, &["rev-parse", &format!("{branch}^")]), base);
    assert_eq!(
        git(&dir, &["log", "-1", "--format=%s|%an", branch]),
        "nox: scaffold stubs and tests|NOX"
    );
    let files = git(&dir, &["show", "--name-only", "--format=", branch]);
    for f in [
        "docs/CONVENTIONS.md",
        "mini/ops.py",
        "mini/stats.py",
        "tests/test_ops.py",
        "tests/test_stats.py",
    ] {
        assert!(files.lines().any(|l| l == f), "{f} not in {files}");
    }
    assert_eq!(
        git(&dir, &["show", &format!("{branch}:mini/stats.py")]),
        "def mean(values: list[float]) -> float:\n    raise NotImplementedError"
    );

    // user's branch and working tree untouched by the whole flow
    assert_eq!(user_snapshot(&dir), before);

    // re-answering an answered request is rejected
    let o = reply(&dir, "plan_reply.md");
    expect(&o, 2);
    assert!(stdout(&o).contains("already answered"), "{}", stdout(&o));
    assert_eq!(event_counts(&dir)["PlanAccepted"], 1);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn dry_run_matches_golden() {
    let dir = setup("golden");
    let o = nox(&dir, &["plan", "--dry-run"]);
    expect(&o, 2); // no run yet
    run_to_accepted(&dir);
    let o = nox(&dir, &["plan", "--dry-run"]);
    expect(&o, 0);
    let golden_path = fixture("dry_run.golden.txt");
    if std::env::var("NOX_UPDATE_GOLDEN").is_ok() {
        std::fs::write(&golden_path, stdout(&o)).unwrap();
    }
    let golden = std::fs::read_to_string(&golden_path).unwrap();
    assert_eq!(stdout(&o), golden);

    // --json variant carries the plan and the parallel start set
    let o = nox(&dir, &["--json", "plan", "--dry-run"]);
    let v: serde_json::Value = serde_json::from_str(stdout(&o).trim()).unwrap();
    assert_eq!(v["type"], "plan");
    assert_eq!(v["parallel_start"], serde_json::json!(["T1", "T2"]));
    assert_eq!(v["plan"]["tasks"].as_array().unwrap().len(), 3);

    // read-only: it works while another process holds the writer lock (a live `nox run`)
    let writer = nox_runtime::Store::open_writer(dir.join(".nox/nox.db")).unwrap();
    let o = nox(&dir, &["plan", "--dry-run"]);
    expect(&o, 0);
    assert_eq!(stdout(&o), golden);
    drop(writer);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn json_mode_is_json_lines() {
    let dir = setup("json");
    for args in [
        vec!["--json", "plan", GOAL],
        vec![
            "--json",
            "plan",
            "--reply",
            fixture("design_reply.md").to_str().unwrap(),
        ],
        vec!["--json", "approve", "--yes"],
    ] {
        let o = nox(&dir, &args);
        for line in stdout(&o).lines() {
            let v: serde_json::Value =
                serde_json::from_str(line).unwrap_or_else(|_| panic!("not JSON: {line}"));
            assert!(v.get("type").is_some(), "{line}");
        }
    }
    // --json approve without --yes is a usage error (no interactive question in JSON mode)
    expect(&nox(&dir, &["--json", "approve"]), 2);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn design_repair_loop_bad_bad_good() {
    let dir = setup("repair");
    expect(&nox(&dir, &["plan", GOAL]), 5);

    let o = reply(&dir, "design_reply_invalid.md");
    expect(&o, 3);
    assert!(stdout(&o).contains("repair round 1 of 3"));
    let r1 = std::fs::read_to_string(dir.join(".nox/prompts/R1-design-1-repair1.md")).unwrap();
    assert!(
        r1.contains("code=D5 path=- message=acceptance has no entries"),
        "{r1}"
    );
    assert!(r1.contains("Previous JSON:"));
    assert!(r1.contains("Return the full corrected JSON in one ```json block."));

    let o = reply(&dir, "no_json_reply.md");
    expect(&o, 3);
    let r2 = std::fs::read_to_string(dir.join(".nox/prompts/R1-design-1-repair2.md")).unwrap();
    assert!(r2.contains("code=NO_JSON_FOUND"), "{r2}");
    assert!(r2.contains("Return ONLY the JSON object in one ```json code block."));

    expect(&reply(&dir, "design_reply.md"), 5);
    assert_eq!(status_json(&dir)["status"], "awaiting_design_approval");
    let counts = event_counts(&dir);
    assert_eq!(counts["DesignReceived"], 3);
    assert_eq!(counts["DesignRequested"], 1);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn design_invalid_four_times_pauses_needs_human() {
    let dir = setup("exhaust");
    expect(&nox(&dir, &["plan", GOAL]), 5);
    for _ in 0..3 {
        expect(&reply(&dir, "design_reply_invalid.md"), 3);
    }
    let o = reply(&dir, "design_reply_invalid.md");
    expect(&o, 4);
    assert!(stdout(&o).contains("needs human"), "{}", stdout(&o));
    assert!(stdout(&o).contains("D5"));
    assert!(!dir.join(".nox/prompts/R1-design-1-repair4.md").exists());
    assert_eq!(status_json(&dir)["status"], "paused");
    // a paused run does not take further replies
    expect(&reply(&dir, "design_reply.md"), 4);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn plan_lint_errors_produce_repair_then_accept() {
    let dir = setup("planrepair");
    expect(&nox(&dir, &["plan", GOAL]), 5);
    expect(&reply(&dir, "design_reply.md"), 5);
    expect(&nox(&dir, &["approve", "--yes"]), 5);
    let o = reply(&dir, "plan_reply_invalid.md");
    expect(&o, 3);
    let r = std::fs::read_to_string(dir.join(".nox/prompts/R1-decompose-1-repair1.md")).unwrap();
    assert!(r.contains("code=P7_WRITE_OVERLAP"), "{r}");
    assert!(r.contains("code=P4"), "{r}");
    expect(&reply(&dir, "plan_reply.md"), 0);
    assert_eq!(status_json(&dir)["status"], "running");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn reject_note_goes_into_next_design_prompt() {
    let dir = setup("reject");
    expect(&nox(&dir, &["plan", GOAL]), 5);
    expect(&reply(&dir, "design_reply.md"), 5);
    let o = nox(&dir, &["reject", "--note", "keep everything in one module"]);
    expect(&o, 5);
    let p2 = std::fs::read_to_string(dir.join(".nox/prompts/R1-design-2.md")).unwrap();
    assert!(p2.contains("The user rejected the previous design"));
    assert!(p2.contains("- keep everything in one module"));
    assert_eq!(status_json(&dir)["status"], "designing");
    // the new request is answerable and the flow continues
    expect(&reply(&dir, "design_reply.md"), 5);
    expect(&nox(&dir, &["approve", "--yes"]), 5);
    // nothing left to approve or reject
    expect(&nox(&dir, &["approve", "--yes"]), 2);
    expect(&nox(&dir, &["reject", "--note", "x"]), 2);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn scaffold_conflict_never_overwrites() {
    let dir = setup("conflict");
    std::fs::write(
        dir.join("mini/ops.py"),
        "def subtract(a, b):\n    return a - b\n",
    )
    .unwrap();
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "user ops"]);
    let before = user_snapshot(&dir);
    expect(&nox(&dir, &["plan", GOAL]), 5);
    expect(&reply(&dir, "design_reply.md"), 5);
    let o = nox(&dir, &["approve", "--yes"]);
    expect(&o, 3);
    assert!(stdout(&o).contains("SCAFFOLD_CONFLICT"), "{}", stdout(&o));
    assert!(stdout(&o).contains("mini/ops.py"));
    assert_eq!(user_snapshot(&dir), before);
    assert!(!event_counts(&dir).contains_key("StubsCommitted"));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn crash_during_provisioning_resumes_without_duplicates() {
    for crash_after in ["DesignApproved", "IntegrationProvisioned", "StubsCommitted"] {
        let dir = setup(&format!("crash-{crash_after}"));
        let before = user_snapshot(&dir);
        expect(&nox(&dir, &["plan", GOAL]), 5);
        expect(&reply(&dir, "design_reply.md"), 5);

        let o = nox_env(&dir, &["approve", "--yes"], Some(crash_after));
        assert_eq!(code(&o), 137, "crash injected after {crash_after}");

        let o = nox(&dir, &["approve", "--yes"]);
        expect(&o, 5);
        assert!(stdout(&o).contains("resumed run R1"), "{}", stdout(&o));
        assert!(dir.join(".nox/prompts/R1-decompose-1.md").exists());

        let counts = event_counts(&dir);
        for kind in [
            "DesignApproved",
            "IntegrationProvisioned",
            "StubsCommitted",
            "PlanRequested",
        ] {
            assert_eq!(
                counts.get(kind),
                Some(&1),
                "{kind} after crash at {crash_after}"
            );
        }
        let base = before.1.clone();
        assert_eq!(
            git(
                &dir,
                &[
                    "rev-list",
                    "--count",
                    &format!("{base}..nox/R1/integration")
                ]
            ),
            "1",
            "exactly one scaffold commit (crash at {crash_after})"
        );
        expect(&reply(&dir, "plan_reply.md"), 0);
        assert_eq!(user_snapshot(&dir), before);
        std::fs::remove_dir_all(&dir).ok();
    }
}
