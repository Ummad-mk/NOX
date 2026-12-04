use nox_protocol::{Design, Plan};

fn pretty<T: schemars::JsonSchema>(_: &str) -> String {
    serde_json::to_string_pretty(&schemars::schema_for!(T)).unwrap()
}

fn check(file: &str, generated: String) {
    let path = format!("{}/../../schemas/{file}", env!("CARGO_MANIFEST_DIR"));
    if std::env::var("BLESS").is_ok() {
        std::fs::write(&path, &generated).unwrap();
    }
    let committed = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path}: {e}"));
    assert_eq!(
        committed.trim(),
        generated.trim(),
        "schema drift in {file}; regenerate with BLESS=1"
    );
}

#[test]
fn design_schema_committed() {
    check("design.schema.json", pretty::<Design>("design"));
}

#[test]
fn plan_schema_committed() {
    check("plan.schema.json", pretty::<Plan>("plan"));
}
