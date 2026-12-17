//! Regenerate committed schemas/*.json. Run: `cargo run -p nox-protocol --example gen_schema`.
fn main() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    std::fs::create_dir_all(&root).unwrap();
    let entries = [
        ("design.schema.json", nox_protocol::design_schema()),
        ("plan.schema.json", nox_protocol::plan_schema()),
        ("task_card.schema.json", nox_protocol::task_card_schema()),
        ("split.schema.json", nox_protocol::split_schema()),
        ("replan.schema.json", nox_protocol::replan_schema()),
        ("check.schema.json", nox_protocol::check_schema()),
        ("event.schema.json", nox_protocol::event_schema()),
    ];
    for (name, schema) in entries {
        let pretty = serde_json::to_string_pretty(&schema).unwrap();
        std::fs::write(root.join(name), pretty + "\n").unwrap();
    }
    println!("wrote schemas to {}", root.display());
}
