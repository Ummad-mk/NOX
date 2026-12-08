//! Subagent charters (`[subagents]`): kind → charter mapping, prompt injection for non-OpenCode
//! backends, `nox subagents`, doctor rows.

mod common;
use common::*;
use nox_runtime::subagents;
use nox_runtime::Config;
use serde_json::json;
use std::path::Path;

fn charters(dir: &Path) {
    let a = dir.join("agents");
    std::fs::create_dir_all(&a).unwrap();
    std::fs::write(
        a.join("modular-coder.md"),
        "---\ndescription: \"Writes small modules\"\nmode: subagent\n---\n\nYou are MODULAR-CODER.\n",
    )
    .unwrap();
    std::fs::write(a.join("test-writer.md"), "You are TEST-WRITER.\n").unwrap();
    std::fs::write(a.join("README.md"), "index\n").unwrap();
}

#[test]
fn parse_reads_description_and_body() {
    let c = subagents::parse(
        "x",
        "---\ndescription: 'Does x'\nmode: subagent\npermissions:\n  edit: allow\n---\nBody line\n",
    );
    assert_eq!(c.description, "Does x");
    assert_eq!(c.body, "Body line");
    let f = c.opencode_agent_file();
    assert!(
        f.starts_with("---\ndescription: Does x\nmode: primary\n---\n"),
        "{f}"
    );
    let plain = subagents::parse("y", "Just a prompt\n");
    assert_eq!(
        (plain.description.as_str(), plain.body.as_str()),
        ("", "Just a prompt")
    );
}

#[test]
fn charter_is_prepended_to_the_prompt_for_a_custom_adapter() {
    let p = project("subprompt", &[]);
    charters(&p.dir.join("x-agents"));
    p.config(2, "[subagents]\nsource = \"x-agents\"\n");
    p.script(json!({"T1": [writes(0, &[("a.txt", "a")])]}));
    let run = p.seed(vec![task("T1", &["a.txt"], &[])]);
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    let prompt =
        std::fs::read_to_string(p.dir.join(format!(".nox/prompts/R{run}-T1-a1.md"))).unwrap();
    assert!(prompt.contains("You are MODULAR-CODER."), "{prompt}");
    let sub = lines.iter().find(|l| l["type"] == "subagents").unwrap();
    assert!(sub["charters"]
        .as_array()
        .unwrap()
        .contains(&json!("implement=modular-coder")));
    assert_eq!(p.show(run, "a.txt").as_deref(), Some("a"));
}

#[test]
fn subagents_command_shows_mapping_and_missing_charters() {
    let p = project("subcmd", &[]);
    charters(&p.dir.join("x-agents"));
    p.config(1, "[subagents]\nsource = \"x-agents\"\n");
    let r = subagents::command(&p.dir, true);
    assert_eq!(r.code, 0);
    let row = |kind: &str| {
        r.lines
            .iter()
            .find(|l| l.json["type"] == "subagent" && l.json["kind"] == kind)
            .map(|l| l.json.clone())
            .unwrap()
    };
    assert_eq!(row("implement")["found"], true);
    assert_eq!(row("test")["found"], true);
    assert_eq!(row("docs")["charter"], "doc-writer");
    assert_eq!(row("docs")["found"], false);
    let all = r.lines.last().unwrap();
    assert_eq!(
        all.json["charters"],
        json!(["modular-coder", "test-writer"])
    );

    let cfg = Config::load_project(&p.dir).unwrap();
    let diag = subagents::diagnose(&p.dir, &cfg);
    let sub = diag.iter().find(|(n, _, _)| *n == "subagents").unwrap();
    assert_eq!(sub.1, "WARN");
    assert!(sub.2.contains("missing: doc-writer, devops"), "{}", sub.2);
}

#[test]
fn remote_source_is_not_fetched_during_a_run() {
    let p = project("subremote", &[]);
    p.config(
        1,
        "[subagents]\nsource = \"https://example.invalid/x-agents.git\"\n",
    );
    p.script(json!({"T1": [writes(0, &[("a.txt", "a")])]}));
    p.seed(vec![task("T1", &["a.txt"], &[])]);
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    assert!(!lines.iter().any(|l| l["type"] == "subagents"));
    let cfg = Config::load_project(&p.dir).unwrap();
    let diag = subagents::diagnose(&p.dir, &cfg);
    let sub = diag.iter().find(|(n, _, _)| *n == "subagents").unwrap();
    assert_eq!(sub.1, "WARN");
    assert!(sub.2.contains("nox subagents --sync"));
}

#[test]
fn doctor_rows_cover_backends_and_their_agent_clis() {
    let p = project("subdoctor", &[]);
    std::fs::write(
        p.dir.join("nox.toml"),
        "[parallel]\nmin_free_ram_mb = 0\n\n[[agents.backends]]\nid = \"oc\"\nprofile = \"opencode\"\n\n\
         [[agents.backends]]\nid = \"mine\"\nprofile = \"custom\"\ncommand = [\"/bin/sh\"]\n",
    )
    .unwrap();
    let cfg = Config::load_project(&p.dir).unwrap();
    let diag = subagents::diagnose(&p.dir, &cfg);
    let backends: Vec<&String> = diag
        .iter()
        .filter(|(n, _, _)| *n == "backend")
        .map(|(_, _, d)| d)
        .collect();
    assert_eq!(backends.len(), 2, "{diag:?}");
    assert!(backends[0].starts_with("oc profile=opencode"));
    assert!(diag
        .iter()
        .any(|(n, _, d)| *n == "agent_cli" && d.starts_with("oc needs `")));
    assert!(diag
        .iter()
        .any(|(n, s, d)| *n == "backend" && *s == "PASS" && d.starts_with("mine")));
}
