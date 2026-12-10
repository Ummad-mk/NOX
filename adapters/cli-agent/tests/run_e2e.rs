//! `nox run` through `nox-cli-agent` with a mixed backend pool (fake `opencode` for implementation
//! tasks, fake `grok` for docs) and X-agents style charters from a local directory.
//! The fakes are shell scripts, so this test is Unix-only.
#![cfg(unix)]

use nox_runtime::nox_protocol::*;
use std::path::{Path, PathBuf};
use std::process::Command;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn script(p: &Path, body: &str) {
    std::fs::write(p, format!("#!/bin/sh\n{body}\n")).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn card(id: &str, kind: TaskKind, file: &str) -> TaskCard {
    TaskCard {
        id: id.into(),
        title: format!("task {id}"),
        kind,
        component: "c".into(),
        goal: format!("create {file}"),
        depends_on: vec![],
        conflicts_with: vec![],
        files_write: vec![file.into()],
        files_read: vec![],
        contracts: vec![],
        locks: vec![],
        steps: vec![],
        boundaries: vec![],
        hints: vec![],
        examples: vec![],
        pitfalls: vec![],
        checks: vec![Check::FileExists {
            id: format!("{id}-c1"),
            tier: OracleTier::O1,
            path: file.into(),
        }],
        difficulty: 2,
        est_context_tokens: 500,
        subagent: None,
        skills: vec![],
    }
}

/// The fake agents write the first `out/<name>.txt` path named in their prompt.
const PICK_FILE: &str = r#"f=$(printf '%s' "$prompt" | grep -o 'out/[A-Za-z0-9]*\.txt' | head -1)
mkdir -p out && printf 'by agent\n' > "$f""#;

#[test]
fn mixed_pool_with_subagent_charters_merges_everything() {
    let root = std::env::temp_dir().join(format!("nox-cli-agent-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("proj")).unwrap();
    let root: PathBuf = std::fs::canonicalize(root).unwrap();
    let dir = root.join("proj");
    git(&dir, &["init", "-q", "-b", "main"]);
    git(&dir, &["config", "user.name", "User"]);
    git(&dir, &["config", "user.email", "user@example.com"]);
    std::fs::write(dir.join(".gitignore"), ".nox/\n").unwrap();
    std::fs::write(dir.join("README.md"), "e2e\n").unwrap();
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "init"]);
    nox_runtime::open_project_store(&dir).unwrap();

    let agents = root.join("x-agents/agents");
    std::fs::create_dir_all(&agents).unwrap();
    std::fs::write(
        agents.join("modular-coder.md"),
        "---\ndescription: Writes small modules\nmode: subagent\ncolor: \"#00ff00\"\npermissions:\n  edit: allow\n---\n\nYou are MODULAR-CODER-CHARTER.\n- Skills: clean-code\n",
    )
    .unwrap();
    let skill = root.join("x-agents/skills/clean-code");
    std::fs::create_dir_all(skill.join("references")).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: clean-code\ndescription: Keep functions small\n---\nCLEAN-CODE-BODY\n",
    )
    .unwrap();
    std::fs::write(skill.join("references/naming.md"), "names\n").unwrap();
    std::fs::write(
        agents.join("doc-writer.md"),
        "---\ndescription: Writes docs\nmode: subagent\nskills: [clean-code]\n---\nYou are DOC-WRITER-CHARTER.\n",
    )
    .unwrap();

    let log = root.join("agents.log");
    let opencode = root.join("opencode");
    script(
        &opencode,
        &format!(
            r#"for a; do prompt="$a"; done
agent=""; prev=""; for a; do [ "$prev" = "--agent" ] && agent="$a"; prev="$a"; done
{{ echo "opencode agent=$agent"; cat ".opencode/agent/$agent.md"; ls .opencode/skills/*/SKILL.md .opencode/skills/*/references/*; echo "prompt=$prompt"; }} >> {log}
mkdir -p .opencode/node_modules && touch .opencode/node_modules/x
{PICK_FILE}
echo '{{"type":"text","part":{{"text":"done"}}}}'
echo '{{"type":"step_finish","part":{{"tokens":{{"input":10,"output":3}}}}}}'"#,
            log = log.display()
        ),
    );
    let grok = root.join("grok");
    script(
        &grok,
        &format!(
            r#"prompt="$2"
{{ echo "grok args=$1"; echo "prompt=$prompt"; }} >> {log}
{PICK_FILE}
echo "docs written""#,
            log = log.display()
        ),
    );
    std::env::set_var("NOX_CLI_AGENT", env!("CARGO_BIN_EXE_nox-cli-agent"));
    std::env::set_var("NOX_OPENCODE_BIN", &opencode);
    std::env::set_var("NOX_GROK_BIN", &grok);

    std::fs::write(
        dir.join("nox.toml"),
        format!(
            r#"[executor]
default_timeout_s = 30

[parallel]
max_parallel_agents = 3
max_parallel_checks = 3
min_free_ram_mb = 0

[subagents]
source = "{}"

[[agents.backends]]
id = "oc"
profile = "opencode"
slots = 2
kinds = ["implement"]

[[agents.backends]]
id = "gb"
profile = "grok-build"
slots = 1
kinds = ["docs"]
"#,
            root.join("x-agents").display()
        ),
    )
    .unwrap();

    let tasks = vec![
        card("T1", TaskKind::Implement, "out/T1.txt"),
        card("T2", TaskKind::Implement, "out/T2.txt"),
        card("D1", TaskKind::Docs, "out/D1.txt"),
    ];
    let plan = Plan {
        plan_version: 1,
        design_version: 1,
        tasks: tasks.clone(),
        groups: vec![TaskGroup {
            id: "G1".into(),
            name: "all".into(),
            task_ids: tasks.iter().map(|t| t.id.clone()).collect(),
            integration_checks: vec![],
        }],
    };
    let run_id = nox_runtime::testing::seed_run(&dir, "e2e", &plan).unwrap();

    let mut lines = vec![];
    let code = nox_runtime::exec::run(
        &dir,
        &nox_runtime::exec::RunOpts::default(),
        false,
        &mut |l| lines.push(l.json.clone()),
    );
    let log_text = std::fs::read_to_string(&log).unwrap_or_default();
    assert_eq!(code, 0, "{lines:#?}\n{log_text}");

    let sub = lines
        .iter()
        .find(|l| l["type"] == "subagents")
        .expect("subagents line");
    let map: Vec<&str> = sub["charters"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(
        map.contains(&"implement=modular-coder") && map.contains(&"docs=doc-writer"),
        "{map:?}"
    );

    let branch = format!("nox/R{run_id}/integration");
    for f in ["out/T1.txt", "out/T2.txt", "out/D1.txt"] {
        assert_eq!(git(&dir, &["show", &format!("{branch}:{f}")]), "by agent");
    }
    let tree = git(&dir, &["ls-tree", "-r", "--name-only", &branch]);
    assert!(
        !tree.contains(".opencode"),
        "agent scratch committed:\n{tree}"
    );

    // OpenCode: charter installed as a primary agent and selected with --agent, not in the prompt
    assert_eq!(
        log_text.matches("opencode agent=nox-modular-coder").count(),
        2,
        "{log_text}"
    );
    assert!(
        log_text.contains("mode: primary")
            && log_text.contains("description: Writes small modules")
    );
    assert!(!log_text.contains("color:") && !log_text.contains("permissions:"));
    // OpenCode: skills installed in the worktree, only named in the prompt
    assert_eq!(
        log_text
            .matches(".opencode/skills/clean-code/SKILL.md")
            .count(),
        2,
        "{log_text}"
    );
    assert!(log_text.contains(".opencode/skills/clean-code/references/naming.md"));
    let oc_prompt =
        std::fs::read_to_string(dir.join(format!(".nox/prompts/R{run_id}-T1-a1.md"))).unwrap();
    assert!(
        oc_prompt.contains("Installed for this task in `.opencode/skills/`"),
        "{oc_prompt}"
    );
    assert!(!oc_prompt.contains("CLEAN-CODE-BODY"));
    // Grok Build: charter prepended to the prompt
    assert!(log_text.contains("grok args=--prompt"), "{log_text}");
    let grok_prompt =
        std::fs::read_to_string(dir.join(format!(".nox/prompts/R{run_id}-D1-a1.md"))).unwrap();
    assert!(grok_prompt.contains("DOC-WRITER-CHARTER"), "{grok_prompt}");
    // Grok Build: no skills directory, so the skill goes into the prompt
    assert!(grok_prompt.contains("### clean-code") && grok_prompt.contains("CLEAN-CODE-BODY"));
    assert!(!grok_prompt.contains("MODULAR-CODER-CHARTER"));

    let backends: Vec<(String, String)> = nox_runtime::exec::tasks(&dir)
        .lines
        .iter()
        .filter(|l| l.json["type"] == "task")
        .map(|l| {
            (
                l.json["task_id"].as_str().unwrap().to_string(),
                l.json["backend"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect();
    assert!(
        backends.contains(&("D1".into(), "gb".into())),
        "{backends:?}"
    );
    assert!(
        backends.contains(&("T1".into(), "oc".into())),
        "{backends:?}"
    );
    let _ = std::fs::remove_dir_all(&root);
}
