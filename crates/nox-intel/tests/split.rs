//! The split prompt and the reply parser (ladder R4): a reply is typed, completed from the parent,
//! checked against the split rules, and its patched plan goes through `plan::lint`.

use nox_core::plan::{self, LintConfig};
use nox_core::split::SplitLimits;
use nox_intel::planner::{parse_split_reply, render_split_prompt, Parsed};
use nox_protocol::*;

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

fn parent() -> TaskCard {
    card("T3", &["core/a.py", "core/b.py"], &["T1"], &["C1"])
}

fn plan() -> Plan {
    Plan {
        plan_version: 1,
        design_version: 1,
        tasks: vec![
            card("T1", &["core/base.py"], &[], &[]),
            parent(),
            card("T4", &["core/c.py"], &["T3"], &[]),
        ],
        groups: vec![TaskGroup {
            id: "G1".into(),
            name: "g".into(),
            task_ids: vec!["T1".into(), "T3".into(), "T4".into()],
            integration_checks: vec![],
        }],
    }
}

fn lcfg() -> LintConfig {
    LintConfig {
        max_dependency_depth: 40,
        max_tasks: 400,
        min_effective_ctx: None,
        allowed_programs: Vec::new,
    }
}

fn reply(children: Vec<TaskCard>) -> String {
    format!(
        "Here is the split:\n```json\n{}\n```\nGood luck.",
        serde_json::to_string_pretty(&SplitReply { children }).unwrap()
    )
}

fn parse(reply: &str) -> Parsed<Vec<TaskCard>> {
    parse_split_reply(
        reply,
        &parent(),
        &plan(),
        &design(),
        &lcfg(),
        &allowed(),
        &SplitLimits::default(),
    )
}

fn good_children() -> Vec<TaskCard> {
    vec![
        card("T3.1", &["core/a.py"], &[], &["C1"]),
        card("T3.2", &["core/b.py"], &["T3.1"], &[]),
    ]
}

fn codes(p: &Parsed<Vec<TaskCard>>) -> Vec<String> {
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
fn a_good_reply_gives_completed_children() {
    let p = parse(&reply(good_children()));
    let Parsed::Valid { value, .. } = p else {
        panic!("{p:?}");
    };
    assert_eq!(value.len(), 2);
    assert_eq!(value[0].id, "T3.1");
    assert_eq!(
        value[0].depends_on,
        ["T1"],
        "no sibling to wait for: starts where the parent would"
    );
    assert_eq!(value[1].depends_on, ["T3.1"]);
}

#[test]
fn a_reply_without_json_or_with_the_wrong_shape_is_rejected() {
    assert_eq!(codes(&parse("I would split it in two.")), ["NO_JSON_FOUND"]);
    let p = parse("```json\n{\"children\": \"two\"}\n```");
    assert!(
        !codes(&p).is_empty() && codes(&p).iter().all(|c| c == "SCHEMA"),
        "{p:?}"
    );
}

#[test]
fn the_split_rules_are_enforced() {
    // one child, and one that writes outside the parent
    let p = parse(&reply(vec![card(
        "T3.1",
        &["core/a.py", "core/other.py"],
        &[],
        &["C1"],
    )]));
    let c = codes(&p);
    for want in ["S1", "S3", "S4"] {
        assert!(c.iter().any(|x| x == want), "{want} in {c:?}");
    }
}

#[test]
fn the_patched_plan_is_linted() {
    // both children write the same file and neither waits for the other: P7
    let kids = vec![
        card("T3.1", &["core/a.py"], &[], &["C1"]),
        card("T3.2", &["core/a.py", "core/b.py"], &[], &[]),
    ];
    let p = parse(&reply(kids));
    assert!(codes(&p).iter().any(|c| c.starts_with("P7")), "{p:?}");
    // an implement child without a check at O3 or above: P8
    let mut weak = good_children();
    weak[1].checks.clear();
    let p = parse(&reply(weak));
    assert!(codes(&p).iter().any(|c| c == "P8"), "{p:?}");
    // the parent's contract lands on no child: P6
    let kids = vec![
        card("T3.1", &["core/a.py"], &[], &[]),
        card("T3.2", &["core/b.py"], &["T3.1"], &[]),
    ];
    let p = parse(&reply(kids));
    assert!(codes(&p).iter().any(|c| c == "P6"), "{p:?}");
}

#[test]
fn the_prompt_carries_the_task_the_failure_and_the_limits() {
    let p = render_split_prompt(
        &parent(),
        "AssertionError: 3 != 4\n",
        Some(&serde_json::json!({"naming": "snake_case"})),
        &design().contracts,
        &SplitLimits::default(),
        &allowed(),
    );
    for part in [
        "# NOX planner request: split",
        "\"id\": \"T3\"",
        "<failure>",
        "AssertionError: 3 != 4",
        "snake_case",
        "children: 2 to 4",
        "max_split_depth: 2",
        "allowed_programs: pytest",
        "\"children\"",
    ] {
        assert!(p.contains(part), "missing `{part}`");
    }
}
