//! D1-D11 + P1-P11 lint fixtures (one failing per rule + valid). + proptest totality.

use nox_core::*;
use nox_protocol::*;

fn comp(id: &str, paths: &[&str], depends_on: Vec<String>) -> Component {
    Component {
        id: id.into(),
        responsibility: "r".into(),
        paths: paths.iter().map(|s| s.to_string()).collect(),
        depends_on,
    }
}

fn valid_design() -> Design {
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
        components: vec![comp("core", &["core/"], vec![])],
        layout: vec!["core/a.py".into(), "tests/test_a.py".into()],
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

const ALLOWED: &[&str] = &["pytest", "python", "cargo", "git"];

#[test]
fn design_valid_ok() {
    let errs = design::validate(
        &valid_design(),
        &ALLOWED.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
    );
    assert!(errs.is_empty(), "{errs:?}");
}

#[test]
fn d_rules_each_failing_fixture() {
    let allowed: Vec<String> = ALLOWED.iter().map(|s| s.to_string()).collect();
    let has = |d: &Design, code: &str| design::validate(d, &allowed).iter().any(|e| e.code == code);

    // D1 cycle + unknown dep
    let mut d = valid_design();
    d.components.push(comp("a", &["a/"], vec!["core".into()]));
    d.components[0].depends_on = vec!["a".into()];
    assert!(has(&d, "D1"), "D1");
    let mut d = valid_design();
    d.components[0].depends_on = vec!["nope".into()];
    assert!(has(&d, "D1"), "D1 unknown");
    // D2 owner + dup id
    let mut d = valid_design();
    d.contracts[0].owner = "nope".into();
    assert!(has(&d, "D2"), "D2 owner");
    let mut d = valid_design();
    d.contracts.push(d.contracts[0].clone());
    assert!(has(&d, "D2"), "D2 dup");
    // D3 file not in layout / not under owner
    let mut d = valid_design();
    d.contracts[0].file = "other/x.py".into();
    assert!(has(&d, "D3"), "D3");
    // D4 overlapping component paths
    let mut d = valid_design();
    d.components.push(comp("x", &["core/"], vec![]));
    assert!(has(&d, "D4"), "D4");
    // D5 acceptance empty / argv[0] not allowed
    let mut d = valid_design();
    d.acceptance.clear();
    assert!(has(&d, "D5"), "D5 empty");
    let mut d = valid_design();
    d.acceptance[0].argv = vec!["noxevil".into()];
    assert!(has(&d, "D5"), "D5 argv");
    // D6 naming empty
    let mut d = valid_design();
    d.conventions.naming = "".into();
    assert!(has(&d, "D6"), "D6");
    // D7 summary too long
    let mut d = valid_design();
    d.summary = "x".repeat(601);
    assert!(has(&d, "D7"), "D7");
    // D9 stub not in layout / test marker
    let mut d = valid_design();
    d.stubs.push(Stub {
        path: "core/nope.py".into(),
        content: "def f()->int:\n    raise NotImplementedError\n".into(),
    });
    assert!(has(&d, "D9"), "D9 stub layout");
    let mut d = valid_design();
    d.test_files.push(TestFile {
        path: "tests/test_a.py".into(),
        content: "def test_x():\n    raise NotImplementedError".into(),
    });
    assert!(has(&d, "D9"), "D9 test marker");
    for evil in [
        "../outside.py",
        "/etc/x.py",
        "C:/x.py",
        "a/../../x.py",
        "..\\x.py",
    ] {
        let mut d = valid_design();
        d.layout.push(evil.into());
        assert!(has(&d, "D9"), "D9 layout path {evil}");
    }
    // D10 impacted_test_argv
    let mut d = valid_design();
    d.tech.impacted_test_argv = Some(vec!["pytest".into()]);
    assert!(has(&d, "D10"), "D10 no files");
    let mut d = valid_design();
    d.tech.impacted_test_argv = Some(vec!["noxevil".into(), "{files}".into()]);
    assert!(has(&d, "D10"), "D10 argv");
}

fn task(id: &str, kind: TaskKind, files_write: Vec<String>) -> TaskCard {
    TaskCard {
        id: id.into(),
        title: "t".into(),
        kind,
        component: "core".into(),
        goal: "g".into(),
        depends_on: vec![],
        conflicts_with: vec![],
        files_write,
        files_read: vec![],
        contracts: vec!["C1".into()],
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
        difficulty: 2,
        est_context_tokens: 100,
        subagent: None,
        skills: vec![],
    }
}

fn valid_plan() -> Plan {
    let t = task("T1", TaskKind::Implement, vec!["core/a.py".into()]);
    Plan {
        plan_version: 1,
        design_version: 1,
        tasks: vec![t],
        groups: vec![TaskGroup {
            id: "G1".into(),
            name: "g".into(),
            task_ids: vec!["T1".into()],
            integration_checks: vec![],
        }],
    }
}

fn lcfg() -> plan::LintConfig {
    plan::LintConfig {
        max_dependency_depth: 40,
        max_tasks: 400,
        min_effective_ctx: None,
        allowed_programs: || vec![],
    }
}

#[test]
fn p_rules_each_failing_fixture() {
    let d = valid_design();
    let allowed: Vec<String> = ALLOWED.iter().map(|s| s.to_string()).collect();
    let has = |p: &Plan, code: &str| {
        plan::lint(p, &d, &lcfg(), &allowed)
            .iter()
            .any(|e| e.code == code)
    };

    assert!(
        plan::lint(&valid_plan(), &d, &lcfg(), &allowed).is_empty(),
        "valid plan"
    );
    // P2 dup id + unknown dep + self
    let mut p = valid_plan();
    p.tasks
        .push(task("T1", TaskKind::Implement, vec!["other.rs".into()]));
    assert!(has(&p, "P2"), "P2 dup");
    let mut p = valid_plan();
    p.tasks[0].depends_on = vec!["T9".into()];
    assert!(has(&p, "P2"), "P2 unknown");
    let mut p = valid_plan();
    p.tasks[0].depends_on = vec!["T1".into()];
    assert!(has(&p, "P2"), "P2 self");
    // P3 cycle
    let mut p = valid_plan();
    p.tasks
        .push(task("T2", TaskKind::Implement, vec!["core/b.py".into()]));
    p.tasks[0].depends_on = vec!["T2".into()];
    p.tasks[1].depends_on = vec!["T1".into()];
    p.groups[0].task_ids.push("T2".into());
    assert!(has(&p, "P3"), "P3");
    // P4 not in group
    let mut p = valid_plan();
    p.groups[0].task_ids.clear();
    assert!(has(&p, "P4"), "P4");
    // P5 contract not in design
    let mut p = valid_plan();
    p.tasks[0].contracts = vec!["C99".into()];
    assert!(has(&p, "P5"), "P5");
    // P7 overlap independent
    let mut p = valid_plan();
    let mut t2 = task("T2", TaskKind::Implement, vec!["core/a.py".into()]);
    t2.contracts = vec![];
    p.tasks.push(t2);
    p.groups[0].task_ids.push("T2".into());
    assert!(has(&p, "P7_WRITE_OVERLAP"), "P7");
    // P8 implement no O3+
    let mut p = valid_plan();
    p.tasks[0].checks.clear();
    assert!(has(&p, "P8"), "P8");
    // P8 argv not allowed
    let mut p = valid_plan();
    if let Check::Command { argv, .. } = &mut p.tasks[0].checks[0] {
        argv[0] = "noxevil".into();
    }
    assert!(has(&p, "P8"), "P8 argv");
    // P10 depth + max tasks
    let p = valid_plan();
    let cfg = plan::LintConfig {
        max_dependency_depth: 0,
        ..lcfg()
    };
    assert!(
        plan::lint(&p, &d, &cfg, &allowed)
            .iter()
            .any(|e| e.code == "P10"),
        "P10 depth"
    );
    // P11 manifest lock
    let mut p = valid_plan();
    p.tasks[0].files_write = vec!["Cargo.toml".into()];
    assert!(has(&p, "P11"), "P11");
}

#[test]
fn p11_auto_fix_adds_the_manifest_lock_once_and_the_plan_then_lints_clean() {
    let d = valid_design();
    let allowed: Vec<String> = ALLOWED.iter().map(|s| s.to_string()).collect();
    let has = |p: &Plan, code: &str| {
        plan::lint(p, &d, &lcfg(), &allowed)
            .iter()
            .any(|e| e.code == code)
    };
    let mut p = valid_plan();
    p.tasks[0].files_write = vec!["web/package.json".into(), "Cargo.toml".into()];
    assert!(has(&p, "P11"));
    let (fixed, warns) = plan::auto_fix_p11(&p);
    assert_eq!(warns.len(), 2, "{warns:?}");
    assert!(warns.iter().all(|w| w.code == "P11"));
    assert!(fixed.tasks[0]
        .locks
        .contains(&"file:package.json".to_string()));
    assert!(fixed.tasks[0]
        .locks
        .contains(&"file:Cargo.toml".to_string()));
    assert!(
        !has(&fixed, "P11"),
        "the fixed plan has nothing left to warn about"
    );
    let (again, warns) = plan::auto_fix_p11(&fixed);
    assert!(warns.is_empty(), "fixing twice adds nothing: {warns:?}");
    assert_eq!(again.tasks[0].locks, fixed.tasks[0].locks);
}

// proptest-style totality: fuzz arbitrary events through step; never panic; deterministic.
proptest::proptest! {
    #[test]
    fn step_total_deterministic(events in proptest::collection::vec(arb_event(), 0..40)) {
        let mut s = state::State::new(1);
        for e in &events {
            let a = step(&s, e);
            let b = step(&s, e);
            proptest::prop_assert_eq!(&a, &b);
            s = a.0;
        }
    }
}

fn arb_event() -> impl proptest::strategy::Strategy<Value = Event> {
    use proptest::prelude::*;
    (0u64..1000, any::<u8>()).prop_map(|(seq, k)| {
        let payload = match k % 12 {
            0 => EventPayload::RunCreated {
                goal: "g".into(),
                config_hash: "h".into(),
            },
            1 => EventPayload::DesignApproved {
                design_version: 1,
                note: None,
            },
            2 => EventPayload::PlanAccepted {
                plan_artifact: None,
                task_count: k as u32 % 3,
                group_count: 1,
            },
            3 => EventPayload::AttemptFinished {
                status: AdapterRunStatus::Crashed,
                summary: None,
                output_artifact: None,
                tokens: None,
            },
            4 => EventPayload::ChecksFinished {
                phase: CheckPhase::PreMerge,
                all_passed: k % 2 == 0,
                failed_check_ids: vec![],
                skipped_check_ids: vec![],
            },
            5 => EventPayload::MergeSucceeded {
                new_head: format!("h{seq}"),
                old_head: "o".into(),
            },
            6 => EventPayload::MergeFailed {
                reason: MergeFailureReason::Conflict,
                details_artifact: None,
            },
            7 => EventPayload::FailureClassified {
                class: FailureClass::Unknown,
                signature: "s".into(),
                evidence_excerpt: "".into(),
            },
            8 => EventPayload::ResourceSample {
                free_ram_mb: 1_000_000,
                cpu_load_pct: None,
                endpoints: serde_json::json!({}),
            },
            9 => EventPayload::TaskCreated {
                card_artifact: None,
                parent: None,
                card: None,
                group_id: None,
            },
            10 => EventPayload::Unknown,
            _ => EventPayload::RunPaused { reason: None },
        };
        let mut e = Event {
            seq,
            v: 1,
            run_id: 1,
            ts: "2026-12-03T00:00:00.000Z".into(),
            task_id: Some(format!("T{}", k % 3)),
            attempt: Some(1),
            candidate: Some(1),
            payload,
        };
        if k % 5 == 0 {
            e.task_id = None;
        }
        e
    })
}
