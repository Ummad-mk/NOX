use nox_protocol::*;

#[test]
fn failure_class_exact_names_roundtrip() {
    // exact enum names from spec 2.11.1
    let names = [
        "SYNTAX",
        "TYPE",
        "TEST_ASSERT",
        "IMPORT_MISSING",
        "EDIT_APPLY_FAILED",
        "CONTRACT_MISMATCH",
        "CONTEXT_MISSING",
        "TASK_TOO_LARGE",
        "BOUNDARY_VIOLATION",
        "INTEGRATION_FAILURE",
        "ENV",
        "TIMEOUT",
        "OOM",
        "INFRA",
        "FLAKY",
        "UNKNOWN",
    ];
    for n in names {
        let s = format!("\"{n}\"");
        let c: FailureClass = serde_json::from_str(&s).unwrap();
        assert_eq!(serde_json::to_string(&c).unwrap(), s);
    }
}

#[test]
fn event_payload_tagged_kind_and_unknown() {
    let e = serde_json::json!({"kind":"RunCreated","goal":"x","config_hash":"h"});
    let p: EventPayload = serde_json::from_value(e).unwrap();
    match p {
        EventPayload::RunCreated { .. } => {}
        _ => panic!("wrong variant"),
    }

    let u = serde_json::json!({"kind":"SomeFutureKind","whatever":1});
    let pu: EventPayload = serde_json::from_value(u.clone()).unwrap();
    match pu {
        EventPayload::Unknown { raw } => assert_eq!(raw, u),
        _ => panic!("expected Unknown"),
    }
}

#[test]
fn design_roundtrip_and_schema() {
    let d = minimal_design();
    let s = serde_json::to_string(&d).unwrap();
    let back: Design = serde_json::from_str(&s).unwrap();
    assert_eq!(d, back);
    let schema = schemars::schema_for!(Design);
    let txt = serde_json::to_string(&schema).unwrap();
    assert!(txt.contains("\"contracts\""));
    assert!(txt.contains("\"conventions\""));
}

#[test]
fn task_kind_and_check_types_exact() {
    let ks = ["implement", "test", "stub", "config", "refactor", "docs"];
    for k in ks {
        let _: TaskKind = serde_json::from_str(&format!("\"{k}\"")).unwrap();
    }
    let cs = ["command", "signature", "file_exists"];
    for c in cs {
        let _: CheckType = serde_json::from_str(&format!("\"{c}\"")).unwrap();
    }
    let ts = ["O1", "O2", "O3", "O4", "O5", "O6", "O7"];
    for t in ts {
        let _: CheckTier = serde_json::from_str(&format!("\"{t}\"")).unwrap();
    }
    let st = ["pass", "fail", "error", "timeout", "skipped", "flaky"];
    for s in st {
        let _: CheckStatus = serde_json::from_str(&format!("\"{s}\"")).unwrap();
    }
}

fn minimal_design() -> Design {
    serde_json::from_value(serde_json::json!({
        "design_version": 1,
        "summary": "x",
        "constraints": [],
        "tech": {"language":"python","framework":null,"database":null,"libraries":[],
                 "package_manager":"pip","test_runner":["pytest"],"lint_commands":[],
                 "typecheck_commands":[],"build_commands":[],"impacted_test_argv":null},
        "components": [],
        "layout": [],
        "stubs": [],
        "test_files": [],
        "contracts": [],
        "conventions": {"naming":"snake_case","errors":"","dates":"","logging":"","imports":"","other":[]},
        "acceptance": [{"id":"A1","description":"x","argv":["pytest"],"timeout_s":600}],
        "risks": []
    })).unwrap()
}
