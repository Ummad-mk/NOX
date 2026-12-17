//! Phase 5a.11: ladder R5 (escalate to a stronger backend by `rank`) end to end, and the routing
//! floor that keeps an escalated task off the weaker backends.

mod common;
use common::*;
use nox_core::state::{State, TaskState};
use nox_protocol::*;
use nox_runtime::backends;
use nox_store::Config;
use serde_json::json;

fn backend(id: &str, rank: u32, slots: u32, default_level: u8) -> nox_store::config::Backend {
    serde_json::from_value(json!({
        "id": id, "profile": "custom", "command": ["x"],
        "rank": rank, "slots": slots, "default_level": default_level,
    }))
    .unwrap()
}

fn two_ranked_backends(p: &Proj, weak: serde_json::Value, strong: serde_json::Value) {
    let mock = env!("CARGO_BIN_EXE_mock-adapter");
    let (a, b) = (
        p.dir.join("script-weak.json"),
        p.dir.join("script-strong.json"),
    );
    for (path, tasks) in [(&a, weak), (&b, strong)] {
        let v = json!({"log_file": p.log.display().to_string(), "tasks": tasks});
        std::fs::write(path, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
    }
    std::fs::write(
        p.dir.join("nox.toml"),
        format!(
            "[executor]\ndefault_timeout_s = 30\n\n[parallel]\nmax_parallel_agents = 2\n\
             max_parallel_checks = 2\nmin_free_ram_mb = 0\nbackoff_s = [0]\n\n\
             [limits]\nmax_split_depth = 0\n\n[verification]\nallowed_programs = [\"sh\"]\n\n\
             [[agents.backends]]\nid = \"weak\"\nprofile = \"custom\"\ncommand = [{mock:?}, \"--script\", {:?}]\nrank = 1\nslots = 2\n\n\
             [[agents.backends]]\nid = \"strong\"\nprofile = \"custom\"\ncommand = [{mock:?}, \"--script\", {:?}]\nrank = 2\nslots = 1\ndefault_level = 5\n",
            a.display().to_string(),
            b.display().to_string(),
        ),
    )
    .unwrap();
}

fn events(p: &Proj, run: i64) -> Vec<EventPayload> {
    nox_runtime::Store::open_readonly(p.dir.join(".nox/nox.db"))
        .unwrap()
        .events_since(run, 0, None)
        .unwrap()
        .into_iter()
        .map(|e| e.payload)
        .collect()
}

#[test]
fn a_task_the_weak_backend_keeps_failing_is_moved_to_the_stronger_one() {
    let p = project("r5", &[]);
    two_ranked_backends(
        &p,
        json!({"T1": [writes(50, &[("x.txt", "bad\n")])]}),
        json!({"T1": [writes(50, &[("x.txt", "good\n")])]}),
    );
    let mut t1 = task("T1", &["x.txt"], &[]);
    t1.checks.push(sh_check(
        "T1-good",
        "grep -q good x.txt || { echo 'x.txt is not good'; exit 1; }",
    ));
    let run = p.seed(vec![t1]);
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    assert_eq!(p.show(run, "x.txt").as_deref(), Some("good\n"));
    assert_eq!(p.tasks()["T1"], ("done".into(), 3, 4));

    let steps: Vec<(u8, serde_json::Value)> = events(&p, run)
        .into_iter()
        .filter_map(|e| match e {
            EventPayload::LadderAdvanced {
                to_rung, change, ..
            } => Some((to_rung, change)),
            _ => None,
        })
        .collect();
    let rungs: Vec<u8> = steps.iter().map(|(r, _)| *r).collect();
    assert_eq!(
        rungs,
        [1, 2, 5],
        "R1, R2, then the third identical failure escalates: {steps:?}"
    );
    assert_eq!(steps[2].1["model"], "strong");
    assert_eq!(steps[2].1["min_rank"], 2);
    assert_eq!(
        steps[2].1["set_level"], 5,
        "the strong backend's default level"
    );
}

#[test]
fn with_no_stronger_backend_the_same_failures_need_a_human() {
    let p = project("r5-none", &[]);
    p.config(1, ALLOW_SH);
    p.script(json!({"T1": [writes(50, &[("x.txt", "bad\n")])]}));
    let mut t1 = task("T1", &["x.txt"], &[]);
    t1.checks.push(sh_check(
        "T1-good",
        "grep -q good x.txt || { echo 'x.txt is not good'; exit 1; }",
    ));
    p.seed(vec![t1]);
    let (code, lines) = p.run(None);
    assert_eq!(code, 4, "{lines:#?}");
    assert_eq!(p.tasks()["T1"].0, "needs_human");
}

fn routing_state() -> (Vec<backends::BackendSpec>, State, TaskState) {
    let mut cfg = Config::default();
    cfg.agents.backends = vec![backend("weak", 1, 4, 0), backend("strong", 2, 1, 0)];
    (
        backends::resolve(&cfg),
        State::new(1),
        TaskState::new("T1", TaskKind::Implement, "c", 2, vec![]),
    )
}

#[test]
fn routing_never_sends_an_escalated_task_below_its_floor() {
    let (b, state, mut t) = routing_state();
    // no floor: the backend with the most free slots
    assert_eq!(backends::select(&b, &state, &t, &[], 0).unwrap().id, "weak");
    t.min_rank = 2;
    assert_eq!(
        backends::select(&b, &state, &t, &[], 0).unwrap().id,
        "strong"
    );
    // the strong one is saturated: rerouting finds nothing it may use, so the task waits
    assert!(backends::reroute(&b, &state, &t, &["strong".into()], 0).is_none());
}

fn prompt(p: &Proj, run: i64, task: &str, attempt: u32) -> String {
    std::fs::read_to_string(
        p.dir
            .join(".nox/prompts")
            .join(format!("R{run}-{task}-a{attempt}.md")),
    )
    .unwrap_or_default()
}

fn contract(id: &str, file: &str, signature: &str) -> Contract {
    Contract {
        id: id.into(),
        kind: ContractKind::Function,
        owner: "c".into(),
        name: id.into(),
        file: file.into(),
        signature: signature.into(),
        behavior: String::new(),
        errors: vec![],
        request: None,
        response: None,
    }
}

#[test]
fn a_module_the_agent_could_not_see_gets_the_wide_context_on_the_next_attempt() {
    // T1 imports `auth.hash`, which T0 merged before T1 started: the failure is CONTEXT_MISSING
    // (R3), and the next prompt carries the file, the interfaces it depends on and the ones its
    // dependent expects it to keep
    let p = project("r3", &[]);
    p.config(1, ALLOW_SH);
    p.script(json!({
        "T0": [writes(50, &[("auth/hash.py", "def hash_password(pw):\n    return pw[::-1]\n")])],
        "T1": [writes(50, &[("api/login.py", "x = 1\n")]), writes(50, &[("api/login.py", "# fixed\n")])],
        "T2": [writes(50, &[("docs/x.md", "x\n")])],
    }));
    let t0 = task("T0", &["auth/hash.py"], &[]);
    let mut t1 = task("T1", &["api/login.py"], &["T0"]);
    t1.checks.push(sh_check(
        "T1-fixed",
        "grep -q fixed api/login.py || { echo \"ModuleNotFoundError: No module named 'auth.hash'\"; exit 1; }",
    ));
    let t2 = task("T2", &["docs/x.md"], &["T1"]);
    let run = p.seed_designed(
        vec![t0, t1, t2],
        &[
            contract("C1", "auth/hash.py", "hash_password(pw: str) -> str"),
            contract("C2", "api/login.py", "login(user: str, pw: str) -> bool"),
        ],
        &[],
    );
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    let failed: Vec<&serde_json::Value> = lines
        .iter()
        .filter(|l| l["type"] == "attempt_failed" && l["task_id"] == "T1")
        .collect();
    assert_eq!(failed.len(), 1, "{lines:#?}");
    assert_eq!(failed[0]["class"], "CONTEXT_MISSING");
    let rungs: Vec<u8> = events(&p, run)
        .into_iter()
        .filter_map(|e| match e {
            EventPayload::LadderAdvanced { to_rung, .. } => Some(to_rung),
            _ => None,
        })
        .collect();
    assert_eq!(rungs, [3]);

    let first = prompt(&p, run, "T1", 1);
    assert!(
        !first.contains("Wider context"),
        "only after the failure:\n{first}"
    );
    let second = prompt(&p, run, "T1", 2);
    for part in [
        "## Wider context",
        "### Files named in the failure",
        "`auth/hash.py`",
        "return pw[::-1]",
        "### Interfaces of the tasks you depend on",
        "`hash_password(pw: str) -> str`",
        "### Interfaces your dependents rely on (keep them)",
        "`login(user: str, pw: str) -> bool`",
    ] {
        assert!(second.contains(part), "missing `{part}`:\n{second}");
    }
    assert_eq!(
        second.matches("return pw[::-1]").count(),
        1,
        "a file named in the failure is not shown again as a dependency's:\n{second}"
    );
    // the other tasks never needed it
    assert!(!prompt(&p, run, "T2", 1).contains("Wider context"));
}
