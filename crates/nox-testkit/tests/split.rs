//! Phase 5a.11b: ladder R4 end to end. A task that keeps failing the same way is parked with a
//! split prompt; the planner's (canned) reply replaces it with children, what depended on it waits
//! for them, and `nox resume` finishes the run.

mod common;
use common::*;
use nox_protocol::*;
use nox_runtime::planning::plan_reply;
use serde_json::{json, Value};

/// T2 writes b.txt and c.txt but the mock only ever writes b.txt: the same failure three times.
/// T3 depends on T2; T9 is independent.
fn project_with_a_task_too_big_for_the_agent(name: &str) -> (Proj, i64) {
    project_with_group_checks(name, vec![])
}

/// The same run, with `group_checks` as the integration checks of its one group.
fn project_with_group_checks(name: &str, group_checks: Vec<Check>) -> (Proj, i64) {
    let p = project(name, &[]);
    p.config(
        1,
        &format!("[limits]\nmax_attempts_per_task = 6\n\n{ALLOW_SH}"),
    );
    p.script(json!({
        "T1": [writes(20, &[("a.txt", "a\n")])],
        "T2": [writes(20, &[("b.txt", "b\n")])],
        "T3": [writes(20, &[("d.txt", "d\n")])],
        "T9": [writes(20, &[("z.txt", "z\n")])],
        "T2.1": [writes(20, &[("b.txt", "b\n")])],
        "T2.2": [writes(20, &[("c.txt", "c\n")])],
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
    let run = p.seed_plan(
        vec![t1, t2, t3, t9],
        vec![("G1", vec!["T1", "T2", "T3", "T9"], group_checks)],
        vec![],
    );
    (p, run)
}

fn child(id: &str, file: &str, deps: &[&str]) -> TaskCard {
    let mut c = task(id, &[file], deps);
    c.checks.push(sh_check_at(
        &format!("{id}-o4"),
        OracleTier::O4,
        &format!("test -f {file}"),
    ));
    c
}

fn reply_file(p: &Proj, name: &str, children: Vec<TaskCard>) -> std::path::PathBuf {
    let path = p.dir.join(name);
    let body = format!(
        "Sure, here is the split:\n```json\n{}\n```\n",
        serde_json::to_string_pretty(&SplitReply { children }).unwrap()
    );
    std::fs::write(&path, body).unwrap();
    path
}

fn good_reply(p: &Proj) -> std::path::PathBuf {
    reply_file(
        p,
        "reply-good.md",
        vec![child("T2.1", "b.txt", &[]), child("T2.2", "c.txt", &[])],
    )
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
fn a_task_that_fails_the_same_way_three_times_asks_for_a_split_and_the_run_goes_on_without_it() {
    let (p, run) = project_with_a_task_too_big_for_the_agent("r4-park");
    let (code, lines) = p.run(None);
    assert_eq!(code, 4, "{lines:#?}");
    let rungs: Vec<u64> = of_type(&lines, "ladder")
        .iter()
        .filter(|l| l["task_id"] == "T2")
        .map(|l| l["to"].as_u64().unwrap())
        .collect();
    assert_eq!(
        rungs,
        [1, 2, 4],
        "R1, R2, then the third identical failure asks for a split"
    );
    let asked = of_type(&lines, "split_requested");
    assert_eq!(asked.len(), 1, "{lines:#?}");
    assert_eq!(asked[0]["task_id"], "T2");
    assert_eq!(asked[0]["request_id"], format!("R{run}-split-T2-1"));
    let prompt =
        std::fs::read_to_string(p.dir.join(format!(".nox/prompts/R{run}-split-T2-1.md"))).unwrap();
    for part in [
        "# NOX planner request: split",
        "\"id\": \"T2\"",
        "c.txt is missing",
        "max_split_depth: 2",
    ] {
        assert!(prompt.contains(part), "missing `{part}`:\n{prompt}");
    }
    let t = p.tasks();
    assert_eq!(t["T2"].0, "needs_human");
    assert_eq!(t["T3"].0, "blocked", "its dependent waits");
    assert_eq!(
        (t["T1"].0.as_str(), t["T9"].0.as_str()),
        ("done", "done"),
        "the rest carries on"
    );
    let summary = of_type(&lines, "run_summary");
    assert!(
        summary[0]["reason"]
            .as_str()
            .unwrap()
            .contains("T2 wait(s) for a split reply"),
        "{summary:#?}"
    );
    let report = nox_runtime::exec::explain(&p.dir, "T2");
    let text: Vec<String> = report.lines.iter().map(|l| l.human.clone()).collect();
    assert!(text.join("\n").contains("waits for a split"), "{text:#?}");
}

#[test]
fn the_reply_replaces_the_task_and_resume_finishes_the_run() {
    let (p, run) = project_with_a_task_too_big_for_the_agent("r4-resume");
    let (code, _) = p.run(None);
    assert_eq!(code, 4);
    let reply = good_reply(&p);
    let report = plan_reply(&p.dir, &reply);
    let human: Vec<String> = report.lines.iter().map(|l| l.human.clone()).collect();
    assert_eq!(report.code, 0, "{human:#?}");
    assert!(
        human.join("\n").contains("T2 split into T2.1, T2.2"),
        "{human:#?}"
    );

    let t = p.tasks();
    assert_eq!(t["T2"].0, "superseded");
    assert_eq!(t["T2.1"].0, "ready", "T1, which T2 waited for, is done");
    assert_eq!(t["T2.2"].0, "ready");
    assert_eq!(t["T3"].0, "pending", "now waits for both children");
    // the `tasks` projection knows the children and what now waits for them
    let store = nox_runtime::Store::open_readonly(p.dir.join(".nox/nox.db")).unwrap();
    let rows = store.tasks(run).unwrap();
    let row = |id: &str| {
        rows.iter()
            .find(|r| r.task_id == id)
            .unwrap_or_else(|| panic!("{id} row"))
    };
    assert_eq!(row("T2").status, "superseded");
    assert!(!row("T2.1").card_artifact.is_empty() && !row("T2.2").card_artifact.is_empty());
    assert_eq!(row("T2.1").group_id, "G1");

    let (code, lines) = p.run_mode(None, true);
    assert_eq!(code, 0, "{lines:#?}");
    let t = p.tasks();
    for id in ["T1", "T2.1", "T2.2", "T3", "T9"] {
        assert_eq!(t[id].0, "done", "{id}: {t:?}");
    }
    assert_eq!(t["T2"].0, "superseded");
    for (file, content) in [
        ("b.txt", "b\n"),
        ("c.txt", "c\n"),
        ("d.txt", "d\n"),
        ("z.txt", "z\n"),
    ] {
        assert_eq!(p.show(run, file).as_deref(), Some(content), "{file}");
    }
    // T3 merged only after both children
    let store = nox_runtime::Store::open_readonly(p.dir.join(".nox/nox.db")).unwrap();
    let order: Vec<String> = store
        .merges(run)
        .unwrap()
        .into_iter()
        .map(|m| m.task_id)
        .collect();
    let pos = |id: &str| {
        order
            .iter()
            .position(|t| t == id)
            .unwrap_or_else(|| panic!("{id} in {order:?}"))
    };
    assert!(
        pos("T3") > pos("T2.1") && pos("T3") > pos("T2.2"),
        "{order:?}"
    );
    assert!(
        !order.contains(&"T2".to_string()),
        "the parent never merged"
    );

    // the log tells the story and replays to the same state
    let ev = events(&p, run);
    let kinds: Vec<&str> = ev.iter().map(|e| e.kind_str()).collect();
    for k in ["PlanRequested", "PlanReceived", "TaskSplit"] {
        assert!(kinds.contains(&k), "{k} in {kinds:?}");
    }
    assert!(p.leftover_worktrees().iter().all(|w| w == "_integration"));
}

#[test]
fn an_invalid_reply_gets_a_repair_prompt_and_a_valid_one_is_then_accepted() {
    let (p, run) = project_with_a_task_too_big_for_the_agent("r4-repair");
    let (code, _) = p.run(None);
    assert_eq!(code, 4);
    // T2.1 writes a file the parent could not
    let bad = reply_file(
        &p,
        "reply-bad.md",
        vec![
            child("T2.1", "b.txt", &[]),
            child("T2.2", "elsewhere.txt", &[]),
        ],
    );
    let report = plan_reply(&p.dir, &bad);
    assert_eq!(
        report.code,
        3,
        "validation error exit: {:#?}",
        report.lines.iter().map(|l| &l.human).collect::<Vec<_>>()
    );
    let codes: Vec<String> = report
        .lines
        .iter()
        .filter(|l| l.json["type"] == "reply_invalid")
        .flat_map(|l| l.json["errors"].as_array().cloned().unwrap_or_default())
        .map(|e| e["code"].as_str().unwrap_or("").to_string())
        .collect();
    assert!(
        codes.contains(&"S3".to_string()) && codes.contains(&"S4".to_string()),
        "{codes:?}"
    );
    let repair = std::fs::read_to_string(
        p.dir
            .join(format!(".nox/prompts/R{run}-split-T2-1-repair1.md")),
    )
    .unwrap();
    assert!(repair.contains("S3"), "{repair}");
    assert_eq!(p.tasks()["T2"].0, "needs_human", "still waiting");

    let report = plan_reply(&p.dir, &good_reply(&p));
    assert_eq!(report.code, 0);
    assert_eq!(p.tasks()["T2"].0, "superseded");
    let (code, lines) = p.run_mode(None, true);
    assert_eq!(code, 0, "{lines:#?}");
}

#[test]
fn a_reply_with_no_json_is_rejected_and_the_task_keeps_waiting() {
    let (p, _) = project_with_a_task_too_big_for_the_agent("r4-nojson");
    p.run(None);
    let path = p.dir.join("reply-prose.md");
    std::fs::write(&path, "I would split it in two.").unwrap();
    let report = plan_reply(&p.dir, &path);
    assert_eq!(report.code, 3);
    assert_eq!(p.tasks()["T2"].0, "needs_human");
}

#[test]
fn retry_cancels_the_split_request_and_gives_the_task_a_fresh_budget() {
    let (p, _) = project_with_a_task_too_big_for_the_agent("r4-retry");
    p.run(None);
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
    assert!(!text.join("\n").contains("waits for a split"), "{text:#?}");
    // with no split open a reply has nothing to answer
    let report = plan_reply(&p.dir, &good_reply(&p));
    assert_ne!(report.code, 0);
}

#[test]
fn a_groups_integration_checks_still_run_after_one_of_its_tasks_was_split() {
    // the group lists T2, which the split supersedes: its checks must follow the children
    let group_check = sh_check_at(
        "G1-all-files",
        OracleTier::O4,
        "test -f a.txt && test -f b.txt && test -f c.txt && test -f d.txt && test -f z.txt",
    );
    let (p, run) = project_with_group_checks("r4-group", vec![group_check]);
    let (code, _) = p.run(None);
    assert_eq!(code, 4);
    assert_eq!(plan_reply(&p.dir, &good_reply(&p)).code, 0);
    let (code, lines) = p.run_mode(None, true);
    assert_eq!(code, 0, "{lines:#?}");
    let ran: Vec<CheckStatus> = events(&p, run)
        .into_iter()
        .filter_map(|e| match e {
            EventPayload::CheckFinished {
                check_id,
                phase: CheckPhase::Checkpoint,
                status,
                ..
            } if check_id == "G1-all-files" => Some(status),
            _ => None,
        })
        .collect();
    assert!(
        !ran.is_empty() && ran.iter().all(|s| *s == CheckStatus::Pass),
        "the group check ran at a checkpoint and passed: {ran:?}"
    );
}
