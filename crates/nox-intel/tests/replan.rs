//! The replan prompt and the reply parser (ladder R6): a reply is typed, refused if it touches the
//! design, checked against the replan rules, and the plan it leaves goes through `plan::lint`.

use nox_core::plan::{self, LintConfig};
use nox_intel::planner::{parse_replan_reply, render_replan_prompt, Parsed};
use nox_protocol::*;
use std::collections::BTreeSet;

const ALLOWED: &[&str] = &["pytest"];

fn allowed() -> Vec<String> {
    ALLOWED.iter().map(|s| s.to_string()).collect()
}

fn design() -> Design {
    Design {
        design_version: 1,
        summary: "s".into(),
        constraints: vec![],
        tech: Tech {
            language: TechLanguage::Python,
            framework: None,
            database: None,
            libraries: vec![],
            package_manager: PackageManager::Pip,
            test_runner: vec!["pytest".into(), "-q".into()],
            lint_commands: vec![],
            typecheck_commands: vec![],
            build_commands: vec![],
            impacted_test_argv: None,
        },
        components: vec![Component {
            id: "core".into(),
            responsibility: "r".into(),
            paths: vec!["core/".into()],
            depends_on: vec![],
        }],
        layout: vec!["core/a.py".into()],
        stubs: vec![],
        test_files: vec![],
        contracts: vec![Contract {
            id: "C1".into(),
            kind: ContractKind::Function,
            owner: "core".into(),
            name: "f".into(),
            file: "core/a.py".into(),
            signature: "f() -> int".into(),
            behavior: "b".into(),
            errors: vec![],
            request: None,
            response: None,
        }],
        conventions: Conventions {
            naming: "snake_case".into(),
            errors: "x".into(),
            dates: "x".into(),
            logging: "x".into(),
            imports: "x".into(),
            other: vec![],
        },
        acceptance: vec![Acceptance {
            id: "A1".into(),
            description: "d".into(),
            argv: vec!["pytest".into(), "-q".into()],
            timeout_s: 600,
        }],
        risks: vec![],
    }
}

fn card(id: &str, writes: &[&str], deps: &[&str], contracts: &[&str]) -> TaskCard {
    TaskCard {
        id: id.into(),
        title: id.into(),
        kind: TaskKind::Implement,
        component: "core".into(),
        goal: "g".into(),
        depends_on: deps.iter().map(|s| s.to_string()).collect(),
        conflicts_with: vec![],
        files_write: writes.iter().map(|s| s.to_string()).collect(),
        files_read: vec![],
        contracts: contracts.iter().map(|s| s.to_string()).collect(),
        locks: vec![],
        steps: vec![],
        boundaries: vec![],
        hints: vec![],
        examples: vec![],
        pitfalls: vec![],
        checks: vec![Check::Command {
            id: format!("{id}-c1"),
            tier: OracleTier::O4,
            argv: vec!["pytest".into(), "-q".into()],
            cwd: ".".into(),
            timeout_s: 120,
            expect: Expect {
                exit_code: 0,
                stdout_regex: None,
                stderr_regex_absent: None,
            },
            env: None,
        }],
        difficulty: 3,
        est_context_tokens: 500,
        subagent: None,
        skills: vec![],
    }
}

/// T1 is done (frozen); T2 and T3 are what the replan replaces.
fn plan() -> Plan {
    Plan {
        plan_version: 1,
        design_version: 1,
        tasks: vec![
            card("T1", &["core/base.py"], &[], &[]),
            card("T2", &["core/a.py"], &["T1"], &["C1"]),
            card("T3", &["core/b.py"], &["T2"], &[]),
        ],
        groups: vec![TaskGroup {
            id: "G1".into(),
            name: "g".into(),
            task_ids: vec!["T1".into(), "T2".into(), "T3".into()],
            integration_checks: vec![],
        }],
    }
}

fn set(ids: &[&str]) -> BTreeSet<String> {
    ids.iter().map(|s| s.to_string()).collect()
}

fn lcfg() -> LintConfig {
    LintConfig {
        max_dependency_depth: 40,
        max_tasks: 400,
        min_effective_ctx: None,
        allowed_programs: Vec::new,
    }
}

fn group(ids: &[&str]) -> TaskGroup {
    TaskGroup {
        id: "G1".into(),
        name: "g".into(),
        task_ids: ids.iter().map(|s| s.to_string()).collect(),
        integration_checks: vec![],
    }
}

fn reply(tasks: Vec<TaskCard>, groups: Vec<TaskGroup>) -> String {
    format!(
        "Here is the replan:\n```json\n{}\n```\n",
        serde_json::to_string_pretty(&ReplanReply { tasks, groups }).unwrap()
    )
}

fn parse(reply: &str) -> Parsed<ReplanReply> {
    parse_replan_reply(
        reply,
        &plan(),
        &set(&["T1"]),
        &set(&["T1", "T2", "T3"]),
        &design(),
        &lcfg(),
        &allowed(),
    )
}

fn good() -> String {
    reply(
        vec![
            card("T10", &["core/a.py"], &["T1"], &["C1"]),
            card("T11", &["core/b.py"], &["T10"], &[]),
        ],
        vec![group(&["T10", "T11"])],
    )
}

fn codes(p: &Parsed<ReplanReply>) -> Vec<String> {
    match p {
        Parsed::Invalid { errors, .. } => errors.iter().map(|e| e.code.clone()).collect(),
        Parsed::Valid { .. } => vec![],
    }
}

#[test]
fn the_fixture_plan_is_clean_to_begin_with() {
    assert!(plan::lint(&plan(), &design(), &lcfg(), &allowed()).is_empty());
}

#[test]
fn a_good_reply_gives_the_new_tasks() {
    let p = parse(&good());
    let Parsed::Valid { value, .. } = p else {
        panic!("{p:?}");
    };
    let ids: Vec<&str> = value.tasks.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, ["T10", "T11"]);
    assert_eq!(value.groups[0].task_ids, ["T10", "T11"]);
}

#[test]
fn a_reply_without_json_or_with_the_wrong_shape_is_rejected() {
    assert_eq!(codes(&parse("Let us start over.")), ["NO_JSON_FOUND"]);
    let p = parse("```json\n{\"tasks\": \"none\", \"groups\": []}\n```");
    assert!(
        !codes(&p).is_empty() && codes(&p).iter().all(|c| c == "SCHEMA"),
        "{p:?}"
    );
}

#[test]
fn a_reply_that_touches_the_design_is_refused() {
    for key in ["contracts", "conventions", "design"] {
        let mut v: serde_json::Value = serde_json::from_str(
            good()
                .split("```json\n")
                .nth(1)
                .unwrap()
                .split("\n```")
                .next()
                .unwrap(),
        )
        .unwrap();
        v[key] = serde_json::json!([]);
        let p = parse(&format!("```json\n{v}\n```"));
        assert_eq!(codes(&p), ["R5"], "{key}: {p:?}");
    }
}

#[test]
fn the_replan_rules_are_enforced() {
    // an old id, a dependency on a replaced task, and no group
    let p = parse(&reply(
        vec![
            card("T2", &["core/a.py"], &["T1"], &["C1"]),
            card("T11", &["core/b.py"], &["T3"], &[]),
        ],
        vec![group(&["T2"])],
    ));
    let c = codes(&p);
    for want in ["R2", "R3", "R4"] {
        assert!(c.iter().any(|x| x == want), "{want} in {c:?}");
    }
}

#[test]
fn the_plan_the_replan_leaves_is_linted() {
    // both write core/a.py and neither waits for the other: P7
    let p = parse(&reply(
        vec![
            card("T10", &["core/a.py"], &["T1"], &["C1"]),
            card("T11", &["core/a.py"], &["T1"], &[]),
        ],
        vec![group(&["T10", "T11"])],
    ));
    assert!(codes(&p).iter().any(|c| c.starts_with("P7")), "{p:?}");
    // an implement task without a check at O3 or above: P8
    let mut weak = card("T11", &["core/b.py"], &["T10"], &[]);
    weak.checks.clear();
    let p = parse(&reply(
        vec![card("T10", &["core/a.py"], &["T1"], &["C1"]), weak],
        vec![group(&["T10", "T11"])],
    ));
    assert!(codes(&p).iter().any(|c| c == "P8"), "{p:?}");
    // the design's contract is covered by no new task: P6
    let p = parse(&reply(
        vec![card("T10", &["core/a.py"], &["T1"], &[])],
        vec![group(&["T10"])],
    ));
    assert!(codes(&p).iter().any(|c| c == "P6"), "{p:?}");
}

#[test]
fn the_prompt_carries_the_report_the_cards_and_the_limits() {
    let report = serde_json::json!({"trigger": {"task_id": "T2", "class": "TEST_ASSERT", "evidence": "3 != 4"}});
    let finished =
        serde_json::json!([{"id": "T1", "title": "T1", "files_write": ["core/base.py"]}]);
    let p = render_replan_prompt(
        &report,
        &finished,
        &plan().tasks[1..],
        Some(&serde_json::json!({"naming": "snake_case"})),
        &design().contracts,
        10,
        400,
        &allowed(),
    );
    for part in [
        "# NOX planner request: replan",
        "<failure_report>",
        "3 != 4",
        "<finished>",
        "core/base.py",
        "<replace>",
        "\"id\": \"T3\"",
        "snake_case",
        "first new id: T10",
        "max_tasks: 400",
        "allowed_programs: pytest",
        "\"groups\"",
    ] {
        assert!(p.contains(part), "missing `{part}`");
    }
}
