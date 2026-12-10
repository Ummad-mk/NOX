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
    let r = subagents::command(&p.dir, subagents::Action::Status { sync: true });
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
         [[agents.backends]]\nid = \"mine\"\nprofile = \"custom\"\ncommand = [\"git\"]\n",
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

/// The layout of the X-agents repository: frontmatter with keys NOX ignores, a `Skills:` loadout
/// line, skill directories with references, commands with a BOM and CRLF.
fn upstream(dir: &Path) {
    let w = |p: &str, c: &str| {
        let f = dir.join(p);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, c).unwrap();
    };
    w(
        "agents/modular-coder.md",
        "---\ndescription: \"Writes small modules\"\nmode: subagent\ncolor: \"#22c55e\"\npermissions:\n  - action: skill\n    pattern: \"*\"\n    behavior: allow\n---\n\nYou are MODULAR-CODER.\nOwns: modules under src/\n- Skills: clean-code, git-ops\n",
    );
    w(
        "agents/test-writer.md",
        "---\ndescription: Tests\n---\nYou are TEST-WRITER.\n",
    );
    w("agents/README.md", "index\n");
    w(
        "skills/clean-code/SKILL.md",
        "---\nname: clean-code\ndescription: Keep functions small\nlicense: MIT\nmetadata:\n  author: x\n---\n# Clean code\nRules.\n",
    );
    w("skills/clean-code/references/naming.md", "names\n");
    w(
        "skills/git-ops/SKILL.md",
        "---\nname: git-ops\ndescription: Git hygiene\n---\nCommit small.\n",
    );
    w("skills/not-a-skill/notes.md", "no SKILL.md here\n");
    w(
        "commands/ship.md",
        "\u{feff}---\r\ndescription: Ship it\r\nagent: modular-coder\r\nsubagent: true\r\n---\r\nRun the release.\r\n",
    );
}

#[test]
fn upstream_layout_is_read_generically() {
    let d = std::env::temp_dir().join(format!("nox-5a-upstream-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    upstream(&d);
    let c = subagents::Catalog::scan(&d);
    let ids: Vec<&str> = c.agents.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(ids, ["modular-coder", "test-writer"]);
    let a = c.agent("modular-coder").unwrap();
    assert_eq!(a.description, "Writes small modules");
    assert_eq!(a.mode, "subagent");
    assert_eq!(a.skills, ["clean-code", "git-ops"]);
    assert_eq!(a.extra["color"], "#22c55e");
    assert!(a.extra["permissions"].contains("behavior: allow"));
    assert!(a.duties().contains("Owns: modules"));
    assert_eq!(a.path, "agents/modular-coder.md");
    let f = a.opencode_agent_file();
    assert!(!f.contains("color") && !f.contains("permissions"), "{f}");

    let skills: Vec<&str> = c.skills.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(skills, ["clean-code", "git-ops"]);
    assert_eq!(
        c.skill("clean-code").unwrap().description,
        "Keep functions small"
    );
    assert!(c
        .skill("clean-code")
        .unwrap()
        .dir
        .join("references/naming.md")
        .is_file());

    let cmd = c.command("ship").unwrap();
    assert_eq!(
        (
            cmd.description.as_str(),
            cmd.agent.as_str(),
            cmd.body.as_str()
        ),
        ("Ship it", "modular-coder", "Run the release.")
    );
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn future_layouts_are_accepted() {
    let d = std::env::temp_dir().join(format!("nox-5a-future-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let w = |p: &str, c: &str| {
        let f = d.join(p);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, c).unwrap();
    };
    // nested groups, unknown keys, list syntaxes, a skill whose directory differs from its name
    w(
        "agents/team/data/etl-builder.md",
        "---\ndescription: >\n  Builds pipelines\nmodel: some/model\ntools: [read, write]\nskills: [sql-style, \"clean-code\"]\n---\nYou are ETL.\n",
    );
    w(
        "agents/reviewer.md",
        "---\r\ndescription: Reviews\r\nskills:\r\n  - clean-code\r\n  - security\r\n---\r\nReview.\r\n",
    );
    w(
        "skill/sql/SKILL.md",
        "---\nname: sql-style\n---\nUse CTEs.\n",
    );
    let c = subagents::Catalog::scan(&d);
    let etl = c.agent("etl-builder").unwrap();
    assert_eq!(etl.skills, ["sql-style", "clean-code"]);
    assert_eq!(etl.extra["model"], "some/model");
    assert_eq!(etl.extra["tools"], "[read, write]");
    assert_eq!(etl.path, "agents/team/data/etl-builder.md");
    assert_eq!(
        c.agent("reviewer").unwrap().skills,
        ["clean-code", "security"]
    );
    assert_eq!(c.agent("reviewer").unwrap().body, "Review.");
    assert_eq!(c.skill("sql-style").unwrap().body, "Use CTEs.");
    let _ = std::fs::remove_dir_all(&d);

    // a skill name is used as a directory name, so it can never be a path
    let evil = std::env::temp_dir().join(format!("nox-5a-evil-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&evil);
    for (dir, name) in [("a", "../../../../escape"), ("b", "x/y"), ("c", "..")] {
        let f = evil.join("skills").join(dir).join("SKILL.md");
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, format!("---\nname: {name}\n---\nBody.\n")).unwrap();
    }
    let ids: Vec<String> = subagents::Catalog::scan(&evil)
        .skills
        .into_iter()
        .map(|s| s.id)
        .collect();
    assert_eq!(ids, ["a", "b", "c"]);
    let _ = std::fs::remove_dir_all(&evil);

    // a flat repository of charters
    let flat = std::env::temp_dir().join(format!("nox-5a-flat-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&flat);
    std::fs::create_dir_all(&flat).unwrap();
    for f in [
        "README.md",
        "AGENTS.md",
        "LICENSE.md",
        "planner.md",
        "coder.md",
    ] {
        std::fs::write(flat.join(f), "x\n").unwrap();
    }
    let ids: Vec<String> = subagents::Catalog::scan(&flat)
        .agents
        .into_iter()
        .map(|a| a.id)
        .collect();
    assert_eq!(ids, ["coder", "planner"]);
    let _ = std::fs::remove_dir_all(&flat);
}

fn commit_all(dir: &Path, msg: &str) -> String {
    git(dir, &["add", "-A"]);
    git(
        dir,
        &[
            "-c",
            "user.name=U",
            "-c",
            "user.email=u@x",
            "commit",
            "-q",
            "-m",
            msg,
        ],
    );
    git(dir, &["rev-parse", "HEAD"])
}

fn sync_line(r: &nox_runtime::planning::Report) -> serde_json::Value {
    assert_eq!(
        r.code,
        0,
        "{:?}",
        r.lines.iter().map(|l| &l.json).collect::<Vec<_>>()
    );
    r.lines
        .iter()
        .find(|l| l.json["type"] == "subagents_synced")
        .unwrap()
        .json
        .clone()
}

#[test]
fn git_source_is_pinned_by_the_lock_and_sync_reports_changes() {
    let p = project("subgit", &[]);
    let up = p
        .dir
        .with_file_name(format!("nox-5a-upstream-git-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&up);
    upstream(&up);
    git(&up, &["init", "-q", "-b", "main"]);
    let c1 = commit_all(&up, "v1");
    git(&up, &["tag", "v1"]);
    // file:///C:/x on Windows (no `\\?\`, no backslashes: they are TOML escapes), file:///x elsewhere
    let path = nox_protocol::spawn::plain_path(&up)
        .display()
        .to_string()
        .replace('\\', "/");
    let url = format!(
        "file://{}{path}",
        if path.starts_with('/') { "" } else { "/" }
    );
    p.config(1, &format!("[subagents]\nsource = \"{url}\"\n"));

    let s = sync_line(&subagents::command(
        &p.dir,
        subagents::Action::Status { sync: true },
    ));
    assert_eq!(s["commit"], c1.as_str());
    assert!(s["added"]
        .as_array()
        .unwrap()
        .contains(&json!("agent:modular-coder")));
    assert!(s["added"]
        .as_array()
        .unwrap()
        .contains(&json!("skill:clean-code")));
    let lock = subagents::read_lock(&p.dir).unwrap();
    assert_eq!(
        (
            lock.commit.as_str(),
            lock.agents,
            lock.skills,
            lock.commands
        ),
        (c1.as_str(), 2, 2, 1)
    );

    // upstream adds an agent, removes a command and edits a charter
    std::fs::write(up.join("agents/doc-writer.md"), "You are DOCS.\n").unwrap();
    std::fs::remove_file(up.join("commands/ship.md")).unwrap();
    std::fs::write(
        up.join("agents/test-writer.md"),
        "You are TEST-WRITER v2.\n",
    )
    .unwrap();
    let c2 = commit_all(&up, "v2");

    // a run never fetches: still the locked commit
    let cfg = Config::load_project(&p.dir).unwrap();
    assert!(subagents::resolve(&p.dir, &cfg)
        .catalog
        .agent("doc-writer")
        .is_none());

    let s = sync_line(&subagents::command(
        &p.dir,
        subagents::Action::Status { sync: true },
    ));
    assert_eq!(s["commit"], c2.as_str());
    assert_eq!(s["added"], json!(["agent:doc-writer"]));
    assert_eq!(s["removed"], json!(["command:ship"]));
    assert_eq!(s["changed"], json!(["agent:test-writer"]));
    assert!(subagents::resolve(&p.dir, &cfg)
        .catalog
        .agent("doc-writer")
        .is_some());

    // the cache drifting away from the lock is undone at run time
    let cache = p.dir.join(subagents::CACHE_DIR);
    let mut lock = subagents::read_lock(&p.dir).unwrap();
    git(&cache, &["fetch", "-q", "--depth", "1", "origin", "v1"]);
    git(&cache, &["checkout", "-q", "--detach", "FETCH_HEAD"]);
    assert_eq!(git(&cache, &["rev-parse", "HEAD"]), c1);
    let r = subagents::resolve(&p.dir, &cfg);
    assert!(
        !r.warnings.iter().any(|w| w.contains("locked commit")),
        "{:?}",
        r.warnings
    );
    assert_eq!(git(&cache, &["rev-parse", "HEAD"]), c2);
    assert!(r.catalog.agent("doc-writer").is_some());

    // a pinned ref
    p.config(
        1,
        &format!("[subagents]\nsource = \"{url}\"\nref = \"v1\"\n"),
    );
    let s = sync_line(&subagents::command(
        &p.dir,
        subagents::Action::Status { sync: true },
    ));
    assert_eq!(s["commit"], c1.as_str());
    assert_eq!(s["ref"], "v1");
    assert_eq!(s["removed"], json!(["agent:doc-writer"]));
    lock = subagents::read_lock(&p.dir).unwrap_or(lock);
    assert_eq!(lock.git_ref, "v1");
    let _ = std::fs::remove_dir_all(&up);
}

#[test]
fn list_and_show_cover_agents_skills_and_commands() {
    let p = project("sublist", &[]);
    upstream(&p.dir.join("x-agents"));
    p.config(1, "[subagents]\nsource = \"x-agents\"\n");
    let r = subagents::command(&p.dir, subagents::Action::List);
    assert_eq!(r.code, 0);
    let of = |t: &str| -> Vec<String> {
        r.lines
            .iter()
            .filter(|l| l.json["type"] == t)
            .map(|l| l.json["id"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(of("agent"), ["modular-coder", "test-writer"]);
    assert_eq!(of("skill"), ["clean-code", "git-ops"]);
    assert_eq!(of("command"), ["ship"]);

    let r = subagents::command(&p.dir, subagents::Action::Show("modular-coder".into()));
    let l = r.lines.last().unwrap();
    assert_eq!(l.json["skills"], json!(["clean-code", "git-ops"]));
    assert!(l.human.contains("You are MODULAR-CODER."));
    let r = subagents::command(&p.dir, subagents::Action::Show("git-ops".into()));
    assert_eq!(r.lines.last().unwrap().json["type"], "skill");
    let r = subagents::command(&p.dir, subagents::Action::Show("nope".into()));
    assert_eq!(r.code, 2);
}

#[test]
fn a_missing_agent_is_a_warning_not_a_failure() {
    let p = project("submissing", &[]);
    upstream(&p.dir.join("x-agents"));
    p.config(
        1,
        "[subagents]\nsource = \"x-agents\"\nimplement = \"ghost\"\n",
    );
    p.script(json!({"T1": [writes(0, &[("a.txt", "a")])]}));
    let run = p.seed(vec![task("T1", &["a.txt"], &[])]);
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    assert!(lines
        .iter()
        .any(|l| l["type"] == "subagents_warning"
            && l["message"].as_str().unwrap().contains("`ghost`")));
    let prompt =
        std::fs::read_to_string(p.dir.join(format!(".nox/prompts/R{run}-T1-a1.md"))).unwrap();
    assert!(!prompt.contains("You are"), "{prompt}");
}

#[test]
fn skills_go_into_the_prompt_within_the_budget() {
    let p = project("subskills", &[]);
    upstream(&p.dir.join("x-agents"));
    p.config(1, "[subagents]\nsource = \"x-agents\"\n");
    p.script(json!({"T1": [writes(0, &[("a.txt", "a")])]}));
    let run = p.seed(vec![task("T1", &["a.txt"], &[])]);
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    let prompt =
        std::fs::read_to_string(p.dir.join(format!(".nox/prompts/R{run}-T1-a1.md"))).unwrap();
    assert!(prompt.contains("You are MODULAR-CODER."), "{prompt}");
    assert!(
        prompt.contains("### clean-code\n\nKeep functions small"),
        "{prompt}"
    );
    assert!(
        prompt.contains("# Clean code") && prompt.contains("Commit small."),
        "{prompt}"
    );

    // a tight budget keeps names and descriptions but drops bodies
    drop(p);
    let p = project("subskillsbudget", &[]);
    upstream(&p.dir.join("x-agents"));
    p.config(
        1,
        "[subagents]\nsource = \"x-agents\"\nmax_skills_tokens = 12\n",
    );
    p.script(json!({"T1": [writes(0, &[("a.txt", "a")])]}));
    let run = p.seed(vec![task("T1", &["a.txt"], &[])]);
    assert_eq!(p.run(None).0, 0);
    let prompt =
        std::fs::read_to_string(p.dir.join(format!(".nox/prompts/R{run}-T1-a1.md"))).unwrap();
    assert!(prompt.contains("### git-ops\n\nGit hygiene"), "{prompt}");
    assert!(
        !prompt.contains("# Clean code") && !prompt.contains("Commit small."),
        "{prompt}"
    );

    // skills off
    drop(p);
    let p = project("subskillsoff", &[]);
    upstream(&p.dir.join("x-agents"));
    p.config(1, "[subagents]\nsource = \"x-agents\"\nskills = false\n");
    p.script(json!({"T1": [writes(0, &[("a.txt", "a")])]}));
    let run = p.seed(vec![task("T1", &["a.txt"], &[])]);
    assert_eq!(p.run(None).0, 0);
    let prompt =
        std::fs::read_to_string(p.dir.join(format!(".nox/prompts/R{run}-T1-a1.md"))).unwrap();
    assert!(!prompt.contains("## Skills"), "{prompt}");
}

#[test]
fn skills_installed_in_a_claude_style_dir_never_reach_the_integration_tree() {
    let p = project("subskillsdir", &[(".claude/settings.json", "{}\n")]);
    upstream(&p.dir.join("x-agents"));
    std::fs::write(
        p.dir.join("nox.toml"),
        format!(
            "[executor]\ndefault_timeout_s = 30\n\n[parallel]\nmax_parallel_agents = 1\nmin_free_ram_mb = 0\n\n\
             [subagents]\nsource = \"x-agents\"\n\n\
             [[agents.backends]]\nid = \"cc\"\ncommand = [{:?}, \"--script\", {:?}]\nskills_dir = \".claude/skills\"\n",
            env!("CARGO_BIN_EXE_mock-adapter"),
            p.script.display().to_string(),
        ),
    )
    .unwrap();
    p.script(json!({"T1": [writes(0, &[("a.txt", "a")])]}));
    let run = p.seed(vec![task("T1", &["a.txt"], &[])]);
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    let prompt =
        std::fs::read_to_string(p.dir.join(format!(".nox/prompts/R{run}-T1-a1.md"))).unwrap();
    assert!(
        prompt.contains("Installed for this task in `.claude/skills/`")
            && prompt.contains("- `clean-code`: Keep functions small"),
        "{prompt}"
    );
    assert!(!prompt.contains("# Clean code"), "{prompt}");
    let tree = git(
        &p.dir,
        &["ls-tree", "-r", "--name-only", &p.integration_branch(run)],
    );
    assert!(
        tree.contains(".claude/settings.json") && !tree.contains("skills"),
        "{tree}"
    );

    // the plan itself: every file of the skill directory, under the backend's directory
    let cfg = Config::load_project(&p.dir).unwrap();
    let r = subagents::resolve(&p.dir, &cfg);
    let b = &nox_runtime::backends::resolve(&cfg)[0];
    let inst = subagents::install::plan(
        r.catalog.agent("modular-coder"),
        &r.catalog,
        b,
        &subagents::install::Options {
            skills: true,
            max_skills_tokens: 3000,
            extra_skills: &["nope".to_string()],
        },
    );
    let files: Vec<&str> = inst.setup_files.iter().map(|(f, _)| f.as_str()).collect();
    assert_eq!(
        files,
        [
            ".claude/skills/clean-code/SKILL.md",
            ".claude/skills/clean-code/references/naming.md",
            ".claude/skills/git-ops/SKILL.md"
        ]
    );
    assert_eq!(inst.missing_skills, ["nope"]);
}

/// A catalog with an agent no config maps: the planner (or a match) must be able to use it.
fn catalog_with_new_agent(dir: &Path) {
    upstream(dir);
    std::fs::write(
        dir.join("agents/frontend-builder.md"),
        "---\ndescription: Builds React user interface components, pages and forms\n---\nYou are FRONTEND.\nOwns: login screens, dashboards\n- Skills: git-ops\n",
    )
    .unwrap();
}

#[test]
fn the_planner_picks_a_catalog_agent_and_extra_skills() {
    let p = project("subplanner", &[]);
    catalog_with_new_agent(&p.dir.join("x-agents"));
    p.config(1, "[subagents]\nsource = \"x-agents\"\n");
    p.script(json!({"T1": [writes(0, &[("a.txt", "a")])], "T2": [writes(0, &[("b.txt", "b")])]}));
    let mut t1 = task("T1", &["a.txt"], &[]);
    t1.subagent = Some("frontend-builder".into());
    t1.skills = vec!["clean-code".into()];
    // a name the catalog does not have falls back to the kind mapping
    let mut t2 = task("T2", &["b.txt"], &[]);
    t2.subagent = Some("ghost".into());
    let run = p.seed(vec![t1.clone(), t2.clone()]);
    let (code, lines) = p.run(None);
    assert_eq!(code, 0, "{lines:#?}");
    let prompt = |t: &str| {
        std::fs::read_to_string(p.dir.join(format!(".nox/prompts/R{run}-{t}-a1.md"))).unwrap()
    };
    let p1 = prompt("T1");
    assert!(p1.starts_with("NOX task mode:"), "{p1}");
    assert!(
        p1.contains("You are FRONTEND.") && !p1.contains("MODULAR-CODER"),
        "{p1}"
    );
    // the agent's own skill plus the task's extra one
    assert!(
        p1.contains("### git-ops") && p1.contains("### clean-code"),
        "{p1}"
    );
    let p2 = prompt("T2");
    assert!(p2.contains("You are MODULAR-CODER."), "{p2}");

    let cfg = Config::load_project(&p.dir).unwrap();
    let r = subagents::resolve(&p.dir, &cfg);
    assert_eq!(
        r.pick(&t1).map(|(a, w)| (a.id.as_str(), w)),
        Some(("frontend-builder", subagents::Pick::Planner))
    );
    assert_eq!(
        r.pick(&t2).map(|(a, w)| (a.id.as_str(), w)),
        Some(("modular-coder", subagents::Pick::Config))
    );
    let mut t3 = task("T3", &["c.txt"], &[]);
    t3.skills = vec!["nope".into()];
    let lint = r.lint(&[t1, t2, t3]);
    let codes: Vec<&str> = lint.iter().map(|(c, _, _)| c.as_str()).collect();
    assert_eq!(codes, ["SUBAGENT_UNKNOWN", "SKILL_UNKNOWN"], "{lint:?}");
    assert!(lint[0].2.contains("`ghost`"));
}

#[test]
fn an_unmapped_kind_is_matched_against_agent_descriptions() {
    let p = project("submatch", &[]);
    catalog_with_new_agent(&p.dir.join("x-agents"));
    p.config(
        1,
        "[subagents]\nsource = \"x-agents\"\nimplement = \"ghost\"\n",
    );
    let cfg = Config::load_project(&p.dir).unwrap();
    let r = subagents::resolve(&p.dir, &cfg);
    let mut ui = task("T1", &["src/Login.tsx"], &[]);
    ui.title = "Login page".into();
    ui.goal = "Build the React login form component with validation".into();
    assert_eq!(
        r.pick(&ui).map(|(a, w)| (a.id.as_str(), w)),
        Some(("frontend-builder", subagents::Pick::Matched))
    );
    // too little overlap: no agent rather than a wrong one
    let mut other = task("T2", &["x.py"], &[]);
    other.title = "Parse invoices".into();
    other.goal = "Parse PDF invoices into rows".into();
    assert!(r.pick(&other).is_none());
}

#[test]
fn the_decompose_prompt_lists_the_catalog() {
    let p = project("subprompt2", &[]);
    catalog_with_new_agent(&p.dir.join("x-agents"));
    p.config(1, "[subagents]\nsource = \"x-agents\"\n");
    let cfg = Config::load_project(&p.dir).unwrap();
    let block = subagents::resolve(&p.dir, &cfg).planner_block(1).unwrap();
    assert!(
        block.starts_with("<agents>\n") && block.ends_with("</agents>\n"),
        "{block}"
    );
    assert!(
        block.contains("- frontend-builder: Builds React user interface"),
        "{block}"
    );
    assert!(
        block.contains("- clean-code: Keep functions small") && block.contains("… 1 more"),
        "{block}"
    );
    let off = Config {
        subagents: nox_runtime::nox_store::config::Subagents {
            provider: "off".into(),
            ..cfg.subagents.clone()
        },
        ..cfg.clone()
    };
    assert!(subagents::resolve(&p.dir, &off).planner_block(10).is_none());
}
