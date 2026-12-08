//! IDE-native subagents and the provider switch (`x-agents` | `ide` | `auto` | `off`). A fake
//! `HOME` holds the user-level IDE directories; this binary owns that variable.

mod common;
use common::*;
use nox_runtime::subagents;
use nox_runtime::Config;
use serde_json::json;
use std::path::{Path, PathBuf};

fn w(base: &Path, rel: &str, text: &str) {
    let f = base.join(rel);
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(f, text).unwrap();
}

/// Project with X-agents in `x-agents/` and a fresh fake home.
fn setup(name: &str) -> (Proj, PathBuf) {
    let p = project(name, &[]);
    let home = p
        .dir
        .with_file_name(format!("nox-5a-home-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    std::env::set_var("HOME", &home);
    w(
        &p.dir.join("x-agents"),
        "agents/modular-coder.md",
        "---\ndescription: X\n---\nYou are XA-CODER.\n",
    );
    (p, home)
}

fn ide_agents(home: &Path) {
    w(
        home,
        ".claude/agents/modular-coder.md",
        "---\nname: modular-coder\ndescription: Claude coder\ntools: Read, Edit\n---\nYou are IDE-CODER.\n",
    );
    w(
        home,
        ".config/opencode/skills/clean-code/SKILL.md",
        "---\nname: clean-code\ndescription: Small functions\n---\nIDE-SKILL-BODY\n",
    );
}

fn run_with(p: &Proj, provider: Option<&str>) -> (i32, Vec<serde_json::Value>, String) {
    p.script(json!({"T1": [writes(0, &[("a.txt", "a")])]}));
    let run = p.seed(vec![task("T1", &["a.txt"], &[])]);
    let mut lines = vec![];
    let code = nox_runtime::exec::run(
        &p.dir,
        &nox_runtime::exec::RunOpts {
            subagents: provider.map(str::to_string),
            ..Default::default()
        },
        false,
        &mut |l| lines.push(l.json.clone()),
    );
    if code == 0 {
        p.assert_invariants();
    }
    let prompt = std::fs::read_to_string(p.dir.join(format!(".nox/prompts/R{run}-T1-a1.md")))
        .unwrap_or_default();
    (code, lines, prompt)
}

fn provider_of(lines: &[serde_json::Value]) -> String {
    lines
        .iter()
        .find(|l| l["type"] == "run_started")
        .map(|l| l["subagents"].as_str().unwrap().to_string())
        .unwrap()
}

#[test]
fn ide_provider_uses_the_installed_agents_and_skills() {
    let (p, home) = setup("ideuse");
    ide_agents(&home);
    p.config(
        1,
        "[subagents]\nsource = \"x-agents\"\nprovider = \"ide\"\n",
    );
    let (code, lines, prompt) = run_with(&p, None);
    assert_eq!(code, 0, "{lines:#?}");
    assert_eq!(provider_of(&lines), "ide");
    assert!(
        prompt.contains("You are IDE-CODER.") && !prompt.contains("XA-CODER"),
        "{prompt}"
    );
    let report = std::fs::read_to_string(p.dir.join(".nox/reports/R1.md")).unwrap();
    assert!(report.contains("- subagents: ide"), "{report}");

    let cfg = Config::load_project(&p.dir).unwrap();
    let r = subagents::resolve(&p.dir, &cfg);
    let a = r.catalog.agent("modular-coder").unwrap();
    assert_eq!(a.origin, "claude-code");
    assert_eq!(a.extra["tools"], "Read, Edit");
    assert!(r.catalog.skill("clean-code").is_some());
    let listed = subagents::command(&p.dir, subagents::Action::List);
    assert!(listed
        .lines
        .iter()
        .any(|l| l.json["id"] == "modular-coder" && l.json["origin"] == "claude-code"));
    let diag = subagents::diagnose(&p.dir, &cfg);
    assert!(diag
        .iter()
        .any(|(n, _, d)| *n == "subagents_provider" && d == "configured ide → ide"));
}

#[test]
fn the_switch_is_saved_in_settings_and_a_run_flag_overrides_it() {
    let (p, home) = setup("ideswitch");
    ide_agents(&home);
    p.config(1, "[subagents]\nsource = \"x-agents\"\n");
    let provider = || {
        let cfg = Config::load_project(&p.dir).unwrap();
        subagents::resolve(&p.dir, &cfg).provider
    };
    assert_eq!(provider(), "x-agents");

    let r = subagents::command(&p.dir, subagents::Action::Use("ide".into()));
    assert_eq!(r.code, 0);
    assert_eq!(r.lines[0].json["provider"], "ide");
    let settings = std::fs::read_to_string(p.dir.join(".nox/settings.toml")).unwrap();
    assert!(settings.contains("provider = \"ide\""), "{settings}");
    assert!(!std::fs::read_to_string(p.dir.join("nox.toml"))
        .unwrap()
        .contains("provider"));
    assert_eq!(provider(), "ide");

    // the run flag wins over the saved setting
    let (code, lines, prompt) = run_with(&p, Some("x-agents"));
    assert_eq!(code, 0, "{lines:#?}");
    assert_eq!(provider_of(&lines), "x-agents");
    assert!(prompt.contains("XA-CODER"), "{prompt}");

    assert_eq!(
        subagents::command(&p.dir, subagents::Action::Use("off".into())).code,
        0
    );
    assert_eq!(provider(), "off");
    let (code, lines, prompt) = run_with(&p, None);
    assert_eq!(code, 0, "{lines:#?}");
    assert_eq!(provider_of(&lines), "off");
    assert!(!prompt.contains("You are"), "{prompt}");

    // auto: IDE agents when present, else X-agents
    assert_eq!(
        subagents::command(&p.dir, subagents::Action::Use("auto".into())).code,
        0
    );
    assert_eq!(provider(), "ide");
    std::fs::remove_dir_all(home.join(".claude")).unwrap();
    assert_eq!(provider(), "x-agents");

    // invalid values change nothing
    let r = subagents::command(&p.dir, subagents::Action::Use("bogus".into()));
    assert_eq!(r.code, 2);
    assert!(std::fs::read_to_string(p.dir.join(".nox/settings.toml"))
        .unwrap()
        .contains("\"auto\""));
    let (code, _, _) = run_with(&p, Some("bogus"));
    assert_eq!(code, 2);
}

#[test]
fn ide_provider_without_agents_warns_and_runs_without_a_charter() {
    let (p, _home) = setup("ideempty");
    p.config(
        1,
        "[subagents]\nsource = \"x-agents\"\nprovider = \"ide\"\n",
    );
    let (code, lines, prompt) = run_with(&p, None);
    assert_eq!(code, 0, "{lines:#?}");
    assert!(lines.iter().any(|l| l["type"] == "subagents_warning"
        && l["message"].as_str().unwrap().contains("no agents found")));
    assert!(!prompt.contains("You are"), "{prompt}");
}

#[test]
fn a_user_level_opencode_agent_is_selected_by_name_not_copied() {
    let (p, home) = setup("idenative");
    w(
        &home,
        ".config/opencode/agent/modular-coder.md",
        "---\ndescription: OC coder\nmode: primary\n---\nYou are OC-CODER.\n",
    );
    w(
        &home,
        ".config/opencode/agent/test-writer.md",
        "---\ndescription: OC tests\nmode: subagent\n---\nYou are OC-TESTER.\n",
    );
    w(
        &p.dir,
        ".opencode/agent/doc-writer.md",
        "---\ndescription: project docs\n---\nYou are OC-DOCS.\n",
    );
    std::fs::write(
        p.dir.join("nox.toml"),
        "[subagents]\nprovider = \"ide\"\n\n[[agents.backends]]\nid = \"oc\"\nprofile = \"opencode\"\n\n\
         [[agents.backends]]\nid = \"gb\"\nprofile = \"grok-build\"\n",
    )
    .unwrap();
    let cfg = Config::load_project(&p.dir).unwrap();
    let r = subagents::resolve(&p.dir, &cfg);
    let b = nox_runtime::backends::resolve(&cfg);
    let opts = subagents::install::Options {
        skills: true,
        max_skills_tokens: 3000,
        extra_skills: &[],
    };
    let plan = |id: &str, backend: usize| {
        subagents::install::plan(r.catalog.agent(id), &r.catalog, &b[backend], &opts)
    };

    // user-level primary agent on OpenCode: select it, copy nothing
    let i = plan("modular-coder", 0);
    assert!(i.setup_files.is_empty(), "{:?}", i.setup_files);
    assert_eq!(
        i.env,
        [("NOX_SUBAGENT".to_string(), "modular-coder".to_string())]
    );
    assert_eq!(i.preamble.as_deref(), Some(subagents::install::TASK_MODE));
    // `mode: subagent` cannot be selected with `opencode run --agent`: installed as primary
    let i = plan("test-writer", 0);
    assert_eq!(i.setup_files[0].0, ".opencode/agent/nox-test-writer.md");
    assert!(i.setup_files[0].1.contains("mode: primary"));
    // a project agent may not be committed, so it is installed under a NOX name
    assert_eq!(r.catalog.agent("doc-writer").unwrap().native, "");
    let i = plan("doc-writer", 0);
    assert_eq!(i.setup_files[0].0, ".opencode/agent/nox-doc-writer.md");
    // a CLI that cannot select agents gets the body in the prompt
    let i = plan("modular-coder", 1);
    assert!(i.env.is_empty() && i.setup_files.is_empty());
    assert!(i.preamble.unwrap().contains("You are OC-CODER."));
}

#[test]
fn the_ide_table_is_configurable() {
    let (p, home) = setup("idetable");
    w(
        &home,
        "tools/a/agents/modular-coder.md",
        "You are TABLE-CODER.\n",
    );
    w(
        &p.dir,
        "my-agents/test-writer.md",
        "You are TABLE-TESTER.\n",
    );
    p.config(
        1,
        "[subagents]\nprovider = \"ide\"\n\n[[subagents.ide]]\nname = \"mytool\"\nagents = [\"~/tools/*/agents\", \"my-agents\"]\n",
    );
    let cfg = Config::load_project(&p.dir).unwrap();
    let r = subagents::resolve(&p.dir, &cfg);
    let ids: Vec<(&str, &str)> = r
        .catalog
        .agents
        .iter()
        .map(|a| (a.id.as_str(), a.origin.as_str()))
        .collect();
    assert_eq!(
        ids,
        [("test-writer", "mytool"), ("modular-coder", "mytool")]
    );
    let (code, lines, prompt) = run_with(&p, None);
    assert_eq!(code, 0, "{lines:#?}");
    assert!(prompt.contains("TABLE-CODER"), "{prompt}");
}
