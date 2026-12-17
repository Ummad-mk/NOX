//! Schema generation test: regenerate from Rust types; fail if committed schemas/*.json drift. (D11/P1.)

fn root() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas")
}

fn check(name: &str, schema: serde_json::Value) {
    let committed = std::fs::read_to_string(root().join(name))
        .unwrap_or_else(|_| panic!("missing committed schema {name}"));
    let regenerated = serde_json::to_string_pretty(&schema).unwrap() + "\n";
    assert_eq!(
        committed, regenerated,
        "schema {name} drifted; run `cargo run -p nox-protocol --example gen_schema`"
    );
}

#[test]
fn schemas_match_committed() {
    check("design.schema.json", nox_protocol::design_schema());
    check("plan.schema.json", nox_protocol::plan_schema());
    check("task_card.schema.json", nox_protocol::task_card_schema());
    check("split.schema.json", nox_protocol::split_schema());
    check("replan.schema.json", nox_protocol::replan_schema());
    check("check.schema.json", nox_protocol::check_schema());
    check("event.schema.json", nox_protocol::event_schema());
}
