//! Phase 5a.11c: ladder R6 end to end. A task that keeps failing the same way, with splitting off
//! and nothing stronger to move to, asks for a replan: new dispatch stops, the run goes quiet and
//! ends with a prompt. The planner's (canned) reply replaces everything unfinished with new tasks,
//! and `nox resume` finishes the run.

mod common;
use common::*;
use nox_protocol::*;
use nox_runtime::planning::plan_reply;
use serde_json::{json, Value};

/// T2 writes b.txt and c.txt but the mock only ever writes b.txt: the same failure three times.
/// T3 depends on T2; T9 is independent. Splitting is off, so the ladder ends in a replan.
fn stuck_project(name: &str, limits: &str) -> (Proj, i64) {
    let p = project(name, &[]);
    p.config(
        1,
        &format!("[limits]\nmax_attempts_per_task = 6\nmax_split_depth = 0\n{limits}\n{ALLOW_SH}"),
    );
    p.script(json!({
        "T1": [writes(20, &[("a.txt", "a\n")])],
        "T2": [writes(20, &[("b.txt", "b\n")])],
        "T3": [writes(20, &[("d.txt", "d\n")])],
        "T9": [writes(20, &[("z.txt", "z\n")])],
        "T10": [writes(20, &[("b.txt", "b\n")])],
        "T11": [writes(20, &[("c.txt", "c\n")])],
        "T12": [writes(20, &[("d.txt", "d\n")])],
    }));
    let with = |mut t: TaskCard, script: &str| {
        t.checks
            .push(sh_check_at(&format!("{}-o4", t.id), OracleTier::O4, script));
        t
    };
    let t1 = with(task("T1", &["a.txt"], &[]), "test -f a.txt");
    let t2 = with(
        task("T2", &["b.txt", "c.txt"], &["T1"]),
        "test -f b.txt && test -f c.txt || { echo 'c.txt is missing'; exit 1; }",
    );
    let t3 = with(task("T3", &["d.txt"], &["T2"]), "test -f d.txt");
    let t9 = with(task("T9", &["z.txt"], &[]), "test -f z.txt");
    let group_check = sh_check_at(
        "G1-all-files",
        OracleTier::O4,
        "test -f a.txt && test -f b.txt && test -f c.txt && test -f d.txt && test -f z.txt",
    );
    let run = p.seed_plan(
        vec![t1, t2, t3, t9],
        vec![("G1", vec!["T1", "T2", "T3", "T9"], vec![group_check])],
        vec![],
    );
    (p, run)
}

fn new_task(id: &str, file: &str, deps: &[&str]) -> TaskCard {
    let mut c = task(id, &[file], deps);
    c.checks.push(sh_check_at(
        &format!("{id}-o4"),
        OracleTier::O4,
        &format!("test -f {file}"),
    ));
    c
}

fn group(ids: &[&str]) -> TaskGroup {
    TaskGroup {
        id: "G1".into(),
        name: "all".into(),
        task_ids: ids.iter().map(|s| s.to_string()).collect(),
        integration_checks: vec![],
    }
}

fn reply_text(v: Value) -> String {
    format!(
        "Here is the replan:\n```json\n{}\n```\n",
        serde_json::to_string_pretty(&v).unwrap()
    )
}

fn write_reply(p: &Proj, name: &str, text: String) -> std::path::PathBuf {
    let path = p.dir.join(name);
    std::fs::write(&path, text).unwrap();
    path
}

fn good_reply_value() -> Value {
    serde_json::to_value(ReplanReply {
        tasks: vec![
            new_task("T10", "b.txt", &["T1"]),
            new_task("T11", "c.txt", &["T1"]),
            new_task("T12", "d.txt", &["T10", "T11"]),
        ],
        groups: vec![group(&["T10", "T11", "T12"])],
    })
    .unwrap()
}

fn good_reply(p: &Proj) -> std::path::PathBuf {
    write_reply(p, "reply-good.md", reply_text(good_reply_value()))
}

fn of_type<'a>(lines: &'a [Value], ty: &str) -> Vec<&'a Value> {
    lines.iter().filter(|l| l["type"] == ty).collect()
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
fn a_task_that_cannot_be_split_or_moved_asks_for_a_replan_and_the_run_goes_quiet() {
    let (p, run) = stuck_project("r6-park", "");
    let (code, lines) = p.run(None);
    assert_eq!(code, 4, "{lines:#?}");
    let rungs: Vec<u64> = of_type(&lines, "ladder")
        .iter()
        .filter(|l| l["task_id"] == "T2")
        .map(|l| l["to"].as_u64().unwrap())
        .collect();
    assert_eq!(
        rungs,
        [1, 2, 6],
        "R1, R2, then R4 and R5 are out and R6 asks for a replan"
    );
    assert_eq!(of_type(&lines, "replan_asked").len(), 1, "{lines:#?}");
    let asked = of_type(&lines, "replan_requested");
    assert_eq!(asked.len(), 1, "{lines:#?}");
    assert_eq!(asked[0]["request_id"], format!("R{run}-replan-1"));
    let prompt =
        std::fs::read_to_string(p.dir.join(format!(".nox/prompts/R{run}-replan-1.md"))).unwrap();
    for part in [
        "# NOX planner request: replan",
        "c.txt is missing",
        "\"trigger\": \"T2\"",
        "<finished>",
        "\"id\": \"T1\"",
        "<replace>",
        "\"id\": \"T3\"",
        "first new id: T10",
    ] {
        assert!(prompt.contains(part), "missing `{part}`:\n{prompt}");
    }
    let t = p.tasks();
    assert_eq!(t["T2"].0, "needs_human");
    assert_eq!((t["T1"].0.as_str(), t["T9"].0.as_str()), ("done", "done"));
    assert_eq!(t["T3"].0, "blocked");
    let summary = of_type(&lines, "run_summary");
    assert!(
        summary[0]["reason"]
            .as_str()
            .unwrap()
            .contains("replan waits for the planner"),
        "{summary:#?}"
    );
    let report = nox_runtime::exec::explain(&p.dir, "T2");
    let text: Vec<String> = report.lines.iter().map(|l| l.human.clone()).collect();
    assert!(text.join("\n").contains("asked for a replan"), "{text:#?}");
}

#[test]
fn the_reply_replaces_what_is_unfinished_and_resume_finishes_the_run() {
    let (p, run) = stuck_project("r6-resume", "");
    assert_eq!(p.run(None).0, 4);
    let report = plan_reply(&p.dir, &good_reply(&p));
    let human: Vec<String> = report.lines.iter().map(|l| l.human.clone()).collect();
    assert_eq!(report.code, 0, "{human:#?}");
    assert!(
        human
            .join("\n")
            .contains("replan applied: T2, T3 replaced by T10, T11, T12"),
        "{human:#?}"
    );

    let t = p.tasks();
    assert_eq!(
        (t["T2"].0.as_str(), t["T3"].0.as_str()),
        ("superseded", "superseded")
    );
    assert_eq!(t["T1"].0, "done", "frozen");
    assert_eq!(
        (t["T10"].0.as_str(), t["T11"].0.as_str()),
        ("ready", "ready")
    );
    assert_eq!(t["T12"].0, "pending");
    // the `tasks` projection knows the new tasks and what they replaced
    let store = nox_runtime::Store::open_readonly(p.dir.join(".nox/nox.db")).unwrap();
    let rows = store.tasks(run).unwrap();
    let row = |id: &str| {
        rows.iter()
            .find(|r| r.task_id == id)
            .unwrap_or_else(|| panic!("{id} row"))
    };
    // (a seeded run has an execution row only for tasks that ran: T2 did, T3 never did)
    assert_eq!(row("T2").status, "superseded");
    assert!(!row("T10").card_artifact.is_empty());
    assert_eq!(row("T12").group_id, "G1");

    let (code, lines) = p.run_mode(None, true);
    assert_eq!(code, 0, "{lines:#?}");
    let t = p.tasks();
    for id in ["T1", "T9", "T10", "T11", "T12"] {
        assert_eq!(t[id].0, "done", "{id}: {t:?}");
    }
    for (file, content) in [
        ("a.txt", "a\n"),
        ("b.txt", "b\n"),
        ("c.txt", "c\n"),
        ("d.txt", "d\n"),
        ("z.txt", "z\n"),
    ] {
        assert_eq!(p.show(run, file).as_deref(), Some(content), "{file}");
    }
    let ev = events(&p, run);
    let kinds: Vec<&str> = ev.iter().map(|e| e.kind_str()).collect();
    for k in [
        "ReplanRequested",
        "PlanRequested",
        "PlanReceived",
        "ReplanApplied",
    ] {
        assert!(kinds.contains(&k), "{k} in {kinds:?}");
    }
    // the group kept its integration check, now over the new tasks, and it ran and passed
    let ran: Vec<CheckStatus> = ev
        .iter()
        .filter_map(|e| match e {
            EventPayload::CheckFinished {
                check_id,
                phase: CheckPhase::Checkpoint,
                status,
                ..
            } if check_id == "G1-all-files" => Some(*status),
            _ => None,
        })
        .collect();
    assert!(
        !ran.is_empty() && ran.iter().all(|s| *s == CheckStatus::Pass),
        "{ran:?}"
    );
    assert!(p.leftover_worktrees().iter().all(|w| w == "_integration"));
}

fn invalid_codes(report: &nox_runtime::planning::Report) -> Vec<String> {
    report
        .lines
        .iter()
        .filter(|l| l.json["type"] == "reply_invalid")
        .flat_map(|l| l.json["errors"].as_array().cloned().unwrap_or_default())
        .map(|e| e["code"].as_str().unwrap_or("").to_string())
        .collect()
}

#[test]
fn an_invalid_reply_gets_a_repair_prompt_and_the_run_stays_open() {
    let (p, run) = stuck_project("r6-repair", "");
    assert_eq!(p.run(None).0, 4);
    // an old id, and a dependency on a task the replan replaces
    let bad = serde_json::to_value(ReplanReply {
        tasks: vec![
            new_task("T2", "b.txt", &["T1"]),
            new_task("T11", "c.txt", &["T3"]),
        ],
        groups: vec![group(&["T2", "T11"])],
    })
    .unwrap();
    let report = plan_reply(&p.dir, &write_reply(&p, "reply-bad.md", reply_text(bad)));
    assert_eq!(
        report.code,
        3,
        "{:#?}",
        report.lines.iter().map(|l| &l.human).collect::<Vec<_>>()
    );
    let codes = invalid_codes(&report);
    assert!(
        codes.contains(&"R2".to_string()) && codes.contains(&"R3".to_string()),
        "{codes:?}"
    );
    let repair = std::fs::read_to_string(
        p.dir
            .join(format!(".nox/prompts/R{run}-replan-1-repair1.md")),
    )
    .unwrap();
    assert!(repair.contains("R2"), "{repair}");
    assert_eq!(p.tasks()["T2"].0, "needs_human", "nothing changed");

    // a reply that touches the design is refused
    let mut with_contracts = good_reply_value();
    with_contracts["contracts"] = json!([]);
    let report = plan_reply(
        &p.dir,
        &write_reply(&p, "reply-contracts.md", reply_text(with_contracts)),
    );
    assert_eq!(report.code, 3);
    assert_eq!(invalid_codes(&report), ["R5"]);

    // and a valid one still goes in afterwards
    assert_eq!(plan_reply(&p.dir, &good_reply(&p)).code, 0);
    let (code, lines) = p.run_mode(None, true);
    assert_eq!(code, 0, "{lines:#?}");
}

#[test]
fn retry_on_the_task_that_asked_cancels_the_replan() {
    let (p, _) = stuck_project("r6-retry", "");
    assert_eq!(p.run(None).0, 4);
    let r = nox_runtime::exec::task_command(&p.dir, "T2", true);
    assert_eq!(
        r.code,
        0,
        "{:#?}",
        r.lines.iter().map(|l| &l.human).collect::<Vec<_>>()
    );
    assert_eq!(
        p.tasks()["T2"].0,
        "ready",
        "T1 is done, so it can run again"
    );
    let report = nox_runtime::exec::explain(&p.dir, "T2");
    let text: Vec<String> = report.lines.iter().map(|l| l.human.clone()).collect();
    assert!(!text.join("\n").contains("asked for a replan"), "{text:#?}");
    // with no replan open a reply has nothing to answer
    assert_ne!(plan_reply(&p.dir, &good_reply(&p)).code, 0);
}

#[test]
fn with_no_replan_budget_the_same_failures_need_a_human() {
    let (p, _) = stuck_project("r6-budget", "max_replans_per_run = 0\n");
    let (code, lines) = p.run(None);
    assert_eq!(code, 4, "{lines:#?}");
    assert!(of_type(&lines, "replan_requested").is_empty(), "{lines:#?}");
    assert_eq!(p.tasks()["T2"].0, "needs_human");
    assert_ne!(
        plan_reply(&p.dir, &good_reply(&p)).code,
        0,
        "nothing to answer"
    );
}

#[test]
fn a_second_checkpoint_failure_with_a_new_cause_asks_for_a_replan() {
    // T2 breaks T1's checks, differently each time: only a checkpoint sees it. The first reset
    // gives T2 another try (R1); the second, with a new cause, asks for a replan (R6)
    let p = project("r6-ckpt", &[]);
    p.config_with(3, "checkpoint_every_merges = 3", ALLOW_SH);
    p.script(json!({
        "T1": [writes(50, &[("a.txt", "a\n")])],
        "T2": [
            writes(400, &[("b.txt", "BROKEN\n"), ("c.txt", "c\n")]),
            writes(50, &[("b.txt", "b\n"), ("c.txt", "BROKEN\n")]),
        ],
        "T3": [writes(900, &[("z.txt", "z\n")])],
        "T10": [writes(50, &[("b.txt", "b\n"), ("c.txt", "c\n")])],
    }));
    let reads = |id: &str, file: &str| {
        sh_check_at(
            id,
            OracleTier::O4,
            &format!(
                "if grep -q BROKEN {file} 2>/dev/null; then echo '{file} is BROKEN'; exit 1; fi"
            ),
        )
    };
    let mut t1 = task("T1", &["a.txt"], &[]);
    t1.checks.push(reads("T1-reads-b", "b.txt"));
    t1.checks.push(reads("T1-reads-c", "c.txt"));
    let mut t2 = task("T2", &["b.txt", "c.txt"], &[]);
    t2.checks.push(sh_check_at(
        "T2-o4",
        OracleTier::O4,
        "test -f b.txt && test -f c.txt",
    ));
    let mut t3 = task("T3", &["z.txt"], &[]);
    t3.checks
        .push(sh_check_at("T3-o4", OracleTier::O4, "test -f z.txt"));
    let run = p.seed(vec![t1, t2, t3]);
    let (code, lines) = p.run(None);
    assert_eq!(code, 4, "{lines:#?}");
    assert_eq!(of_type(&lines, "integration_reset").len(), 2, "{lines:#?}");
    assert_eq!(of_type(&lines, "replan_requested").len(), 1, "{lines:#?}");
    let t = p.tasks();
    assert_eq!(t["T2"].0, "needs_human", "the culprit waits for the replan");
    let prompt =
        std::fs::read_to_string(p.dir.join(format!(".nox/prompts/R{run}-replan-1.md"))).unwrap();
    assert!(prompt.contains("\"trigger\": \"T2\""), "{prompt}");

    // T1 and T3 are done and frozen; the replan gives T2's work to a new task
    let reply = serde_json::to_value(ReplanReply {
        tasks: vec![new_task("T10", "b.txt", &["T1"])],
        groups: vec![group(&["T10"])],
    })
    .unwrap();
    let mut reply = reply;
    reply["tasks"][0]["files_write"] = json!(["b.txt", "c.txt"]);
    let report = plan_reply(&p.dir, &write_reply(&p, "reply-ckpt.md", reply_text(reply)));
    let human: Vec<String> = report.lines.iter().map(|l| l.human.clone()).collect();
    assert_eq!(report.code, 0, "{human:#?}");
    let (code, lines) = p.run_mode(None, true);
    assert_eq!(code, 0, "{lines:#?}");
    assert_eq!(p.tasks()["T10"].0, "done");
    assert_eq!(p.show(run, "c.txt").as_deref(), Some("c\n"));
}
