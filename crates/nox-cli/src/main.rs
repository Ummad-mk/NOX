//! nox-cli: binary `nox`. CLI + exit codes (NOX spec 2.9). --json = JSON Lines.

use clap::{Parser, Subcommand};
use nox_runtime::backends::on_path;
use nox_runtime::exec;
use nox_runtime::exit::*;
use nox_runtime::planning::{self, Report};
use nox_runtime::{Config, Store};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::Command as SysCommand;

#[derive(Parser)]
#[command(name = "nox", version, about = "NOX — Neural Orchestration eXpert")]
struct Cli {
    /// project dir (default cwd)
    #[arg(long, global = true, default_value = ".")]
    project: PathBuf,
    /// machine output: JSON Lines, no human text
    #[arg(long, global = true)]
    json: bool,
    /// log level
    #[arg(short, long, global = true, action = clap::ArgAction::Count)]
    verbose: u8,
    /// disable color
    #[arg(long, global = true)]
    no_color: bool,
    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Create `.nox/`, `nox.toml`, DB; verify git (offer `git init`).
    Init {
        /// run `git init` if not a git repo
        #[arg(long)]
        git_init: bool,
    },
    /// Check git, adapter, model endpoints, FTS5, free RAM, write permissions. PASS/WARN/FAIL.
    Doctor,
    /// Run/resume status. Shows "no run" if none.
    Status {
        #[arg(long)]
        run: Option<i64>,
    },
    /// Start a run: `nox plan "<goal>"` writes the design prompt file (exit 5).
    /// `--reply <file>` feeds back the planner's reply; `--dry-run` previews the accepted plan.
    Plan {
        /// what the run should build
        goal: Option<String>,
        /// planner reply file for the open request
        #[arg(long, value_name = "FILE", conflicts_with_all = ["goal", "dry_run"])]
        reply: Option<PathBuf>,
        /// print the accepted plan as a table + parallelism preview
        #[arg(long, conflicts_with = "goal")]
        dry_run: bool,
    },
    /// Approve the design awaiting approval → integration branch, stubs/tests commit, decompose prompt.
    Approve {
        /// skip the confirmation question
        #[arg(long)]
        yes: bool,
        /// note recorded with the approval
        #[arg(long)]
        note: Option<String>,
    },
    /// Reject the design awaiting approval; the note is appended to the next design prompt.
    Reject {
        #[arg(long)]
        note: String,
    },
    /// Execute the accepted plan with parallel agents (exit 0 merged, 4 needs human, 5 paused).
    Run {
        /// override `parallel.max_parallel_agents` for this run
        #[arg(long, value_name = "N")]
        max_parallel: Option<u32>,
        /// where agents come from for this run: x-agents | ide | auto | off
        #[arg(long, value_name = "PROVIDER")]
        subagents: Option<String>,
    },
    /// Continue a paused or interrupted run.
    Resume {
        #[arg(long, value_name = "N")]
        max_parallel: Option<u32>,
        #[arg(long, value_name = "PROVIDER")]
        subagents: Option<String>,
    },
    /// List the run's tasks with status, attempts and backend.
    Tasks,
    /// Pause the run: no new dispatch; `--hard` also cancels running attempts (not counted).
    Pause {
        #[arg(long)]
        hard: bool,
    },
    /// Explain one task: attempts, failures, ladder steps, and what to do next.
    Explain { task: String },
    /// Give a needs-human / blocked / abandoned task a fresh attempt budget.
    Retry { task: String },
    /// Give up on a task (its dependents become blocked).
    Abandon { task: String },
    /// Replay the event log and check it is deterministic and invariant-clean.
    Replay,
    /// Show the task-kind → subagent charter mapping; `--sync` clones/pulls `[subagents] source`.
    Subagents {
        /// fetch `[subagents] source` (at `ref`) and record `.nox/subagents.lock`
        #[arg(long)]
        sync: bool,
        #[command(subcommand)]
        action: Option<SubagentsCmd>,
    },
    /// Version info.
    Version,
}

#[derive(Subcommand)]
enum SubagentsCmd {
    /// Every agent, skill and command in the catalog.
    List,
    /// One agent, skill or command in full.
    Show { id: String },
    /// Switch where agents come from (saved in .nox/settings.toml): x-agents | ide | auto | off
    Use { provider: String },
}

fn out(json: bool, obj: serde_json::Value, human: &str) {
    if json {
        say(obj);
    } else {
        say(human);
    }
}

/// `println!` panics when the reader is gone (`nox run | head`), which would kill a run halfway.
/// Stop printing instead and keep working.
fn say(text: impl std::fmt::Display) {
    let _ = writeln!(std::io::stdout().lock(), "{text}");
}

fn print_report(json: bool, r: &Report) -> i32 {
    for l in &r.lines {
        out(json, l.json.clone(), &l.human);
    }
    r.code
}

fn main() {
    let cli = Cli::parse();
    let code = real_main(cli);
    std::process::exit(code);
}

fn real_main(cli: Cli) -> i32 {
    let json = cli.json;
    let project = std::fs::canonicalize(&cli.project)
        .map(|p| nox_protocol::spawn::plain_path(&p))
        .unwrap_or(cli.project.clone());
    match cli.command.unwrap_or(Cmd::Status { run: None }) {
        Cmd::Version => {
            out(
                json,
                serde_json::json!({"type":"version","version":env!("CARGO_PKG_VERSION")}),
                env!("CARGO_PKG_VERSION"),
            );
            EX_OK
        }
        Cmd::Init { git_init } => cmd_init(&project, json, git_init),
        Cmd::Doctor => cmd_doctor(&project, json),
        Cmd::Status { run } => cmd_status(&project, json, run),
        Cmd::Plan {
            goal,
            reply,
            dry_run,
        } => match (goal, reply, dry_run) {
            (_, Some(file), _) => print_report(json, &planning::plan_reply(&project, &file)),
            (_, None, true) => print_report(json, &planning::dry_run(&project)),
            (Some(goal), None, false) => print_report(json, &planning::plan_start(&project, &goal)),
            (None, None, false) => {
                out(
                    json,
                    serde_json::json!({"type":"error","code":"USAGE","message":"give a goal, --reply <file>, or --dry-run"}),
                    "usage: nox plan \"<goal>\" | nox plan --reply <file> | nox plan --dry-run",
                );
                EX_USAGE
            }
        },
        Cmd::Approve { yes, note } => cmd_approve(&project, json, yes, note.as_deref()),
        Cmd::Reject { note } => print_report(json, &planning::reject(&project, &note)),
        Cmd::Run {
            max_parallel,
            subagents,
        } => cmd_run(&project, json, max_parallel, subagents, false),
        Cmd::Resume {
            max_parallel,
            subagents,
        } => cmd_run(&project, json, max_parallel, subagents, true),
        Cmd::Tasks => print_report(json, &exec::tasks(&project)),
        Cmd::Pause { hard } => print_report(json, &exec::pause(&project, hard)),
        Cmd::Explain { task } => print_report(json, &exec::explain(&project, &task)),
        Cmd::Retry { task } => print_report(json, &exec::task_command(&project, &task, true)),
        Cmd::Abandon { task } => print_report(json, &exec::task_command(&project, &task, false)),
        Cmd::Replay => print_report(json, &exec::replay(&project)),
        Cmd::Subagents { sync, action } => {
            use nox_runtime::subagents::Action;
            let action = match action {
                None => Action::Status { sync },
                Some(SubagentsCmd::List) => Action::List,
                Some(SubagentsCmd::Show { id }) => Action::Show(id),
                Some(SubagentsCmd::Use { provider }) => Action::Use(provider),
            };
            if sync && !matches!(action, Action::Status { .. }) {
                let r = nox_runtime::subagents::command(&project, Action::Status { sync: true });
                if r.code != EX_OK {
                    return print_report(json, &r);
                }
            }
            print_report(json, &nox_runtime::subagents::command(&project, action))
        }
    }
}

fn cmd_run(
    project: &std::path::Path,
    json: bool,
    max_parallel: Option<u32>,
    subagents: Option<String>,
    resume: bool,
) -> i32 {
    let opts = exec::RunOpts {
        max_parallel,
        subagents,
    };
    exec::install_interrupt_handler();
    exec::run(project, &opts, resume, &mut |l| {
        out(json, l.json.clone(), &l.human);
        std::io::stdout().flush().ok();
    })
}

fn cmd_approve(project: &std::path::Path, json: bool, yes: bool, note: Option<&str>) -> i32 {
    if json && !yes {
        out(
            json,
            serde_json::json!({"type":"error","code":"USAGE","message":"--json needs --yes (no interactive confirmation)"}),
            "",
        );
        return EX_USAGE;
    }
    let screen = planning::approval_screen(project);
    let code = print_report(json, &screen);
    if code != EX_OK {
        return code;
    }
    if !yes {
        let _ = write!(std::io::stdout().lock(), "\nApprove this design? [y/N] ");
        std::io::stdout().flush().ok();
        let mut answer = String::new();
        std::io::stdin().lock().read_line(&mut answer).ok();
        if !matches!(answer.trim(), "y" | "Y" | "yes") {
            say("not approved; nothing changed (use `nox reject --note \"…\"` to ask for a new design)");
            return EX_WAITING;
        }
    }
    print_report(json, &planning::approve(project, note))
}

const NOX_TOML_TEMPLATE: &str = include_str!("nox.toml.template");

fn cmd_init(project: &std::path::Path, json: bool, git_init: bool) -> i32 {
    // verify git present
    if !on_path("git") {
        out(
            json,
            serde_json::json!({"type":"error","code":"TOOL_MISSING","message":"git not found"}),
            "git not found (required external tool missing)",
        );
        return EX_TOOL_MISSING;
    }
    let in_git = git(project, &["rev-parse", "--is-inside-work-tree"])
        .map(|o| o.trim() == "true")
        .unwrap_or(false);
    let fail = |code: &str, message: String| {
        out(
            json,
            serde_json::json!({"type":"error","code":code,"message":message}),
            &message,
        );
        EX_UNEXPECTED
    };
    if !in_git {
        if git_init {
            if git(project, &["init"]).is_none() {
                return fail(
                    "GIT_INIT",
                    format!("`git init` failed in {}", project.display()),
                );
            }
        } else {
            out(
                json,
                serde_json::json!({"type":"error","code":"NOT_GIT","message":"not a git repository; use --git-init"}),
                "not a git repository (offer `git init` with --git-init)",
            );
            return EX_VALIDATION;
        }
    }

    let nox_dir = project.join(".nox");
    for d in [
        "artifacts",
        "worktrees",
        "prompts",
        "replies",
        "reports",
        "cache",
    ] {
        if let Err(e) = std::fs::create_dir_all(nox_dir.join(d)) {
            return fail(
                "IO",
                format!("cannot create {}: {e}", nox_dir.join(d).display()),
            );
        }
    }

    // nox.toml (do not overwrite existing)
    let toml_path = project.join("nox.toml");
    if !toml_path.exists() {
        if let Err(e) = nox_runtime::atomic_write(&toml_path, NOX_TOML_TEMPLATE.as_bytes()) {
            return fail("IO", format!("cannot write {}: {e}", toml_path.display()));
        }
    }

    // .gitignore add .nox/
    let gi = project.join(".gitignore");
    let mut content = std::fs::read_to_string(&gi).unwrap_or_default();
    if !content
        .lines()
        .any(|l| l.trim() == ".nox/" || l.trim() == ".nox")
    {
        if !content.is_empty() && !content.ends_with('\n') {
            content.push('\n');
        }
        content.push_str(".nox/\n");
        if let Err(e) = nox_runtime::atomic_write(&gi, content.as_bytes()) {
            return fail("IO", format!("cannot write {}: {e}", gi.display()));
        }
    }

    // create DB
    let db_path = nox_dir.join("nox.db");
    match Store::open_writer(&db_path) {
        Ok(mut store) => {
            let _ = store.append(vec![nox_protocol::NewEvent {
                run_id: 0,
                ts: nox_runtime::nox_store::now_rfc3339_ms(),
                task_id: None,
                attempt: None,
                candidate: None,
                payload: nox_protocol::EventPayload::ProjectInitialized {
                    root_path: project.display().to_string(),
                },
            }]);
            store.flush().ok();
        }
        Err(e) => {
            out(
                json,
                serde_json::json!({"type":"error","code":e.code(),"message":e.to_string()}),
                &format!("failed to create DB: {e}"),
            );
            return EX_UNEXPECTED;
        }
    }

    out(
        json,
        serde_json::json!({"type":"initialized","nox_dir":nox_dir.display().to_string(),"nox_toml":toml_path.display().to_string()}),
        &format!("initialized .nox/ + nox.toml in {}", project.display()),
    );
    EX_OK
}

struct Check {
    name: &'static str,
    status: &'static str,
    detail: String,
}

fn cmd_doctor(project: &std::path::Path, json: bool) -> i32 {
    let mut checks: Vec<Check> = Vec::new();

    // git present + version
    match git(project, &["--version"]) {
        Some(v) => checks.push(Check {
            name: "git_present",
            status: "PASS",
            detail: v.trim().into(),
        }),
        None => checks.push(Check {
            name: "git_present",
            status: "FAIL",
            detail: "git not found".into(),
        }),
    }
    // project is a git repo
    let in_git = git(project, &["rev-parse", "--is-inside-work-tree"])
        .map(|o| o.trim() == "true")
        .unwrap_or(false);
    checks.push(Check {
        name: "git_repo",
        status: if in_git { "PASS" } else { "FAIL" },
        detail: format!("{}", project.display()),
    });

    // .nox writable
    let nox_dir = project.join(".nox");
    let writable = std::fs::create_dir_all(&nox_dir).is_ok() && {
        let probe = nox_dir.join(".writetest");
        let ok = std::fs::write(&probe, b"").is_ok();
        let _ = std::fs::remove_file(&probe);
        ok
    };
    checks.push(Check {
        name: "nox_writable",
        status: if writable { "PASS" } else { "FAIL" },
        detail: nox_dir.display().to_string(),
    });

    // FTS5 usable
    let fts5 = nox_runtime::nox_store::fts5_available();
    checks.push(Check {
        name: "fts5",
        status: if fts5 { "PASS" } else { "FAIL" },
        detail: "rusqlite bundled + FTS5 (F2)".into(),
    });

    // nox.toml loads; a broken one is FAIL, and the rows below then check the defaults
    let cfg = match Config::load_project(project) {
        Ok(cfg) => {
            checks.push(Check {
                name: "config",
                status: "PASS",
                detail: "nox.toml loads".into(),
            });
            cfg
        }
        Err(e) => {
            checks.push(Check {
                name: "config",
                status: "FAIL",
                detail: format!("{e} (the checks below use the defaults)"),
            });
            Config::default()
        }
    };

    // free RAM >= min_free_ram_mb
    let free = nox_runtime::free_ram_mb();
    let min = cfg.parallel.min_free_ram_mb;
    checks.push(Check {
        name: "free_ram",
        status: if free >= min { "PASS" } else { "WARN" },
        detail: format!("free_ram_mb={free} min_free_ram_mb={min}"),
    });

    // adapter binary found (WARN)
    let adapter = if cfg.executor.adapter_cmd.is_empty() {
        cfg.executor.adapter.clone()
    } else {
        cfg.executor.adapter_cmd[0].clone()
    };
    let adapter_ok = on_path(&adapter) || std::path::Path::new(&adapter).exists();
    checks.push(Check {
        name: "adapter_binary",
        status: if adapter_ok { "PASS" } else { "WARN" },
        detail: format!("adapter={adapter} (no-lock-in; any tool)"),
    });

    // backends, their agent CLIs, subagent charters (WARN)
    for (name, status, detail) in nox_runtime::subagents::diagnose(project, &cfg) {
        checks.push(Check {
            name,
            status,
            detail,
        });
    }

    // model endpoints reachable (timeout 2s; WARN in Phase 1)
    if cfg.models.list.is_empty() {
        checks.push(Check {
            name: "model_endpoints",
            status: "WARN",
            detail: "no models configured".into(),
        });
    }
    for m in &cfg.models.list {
        let reachable = endpoint_reachable(&m.endpoint, 2);
        checks.push(Check {
            name: "model_endpoint",
            status: if reachable { "PASS" } else { "WARN" },
            detail: format!("{} {} reachable={reachable}", m.id, m.endpoint),
        });
    }

    let any_fail = checks.iter().any(|c| c.status == "FAIL");
    let json_checks: Vec<serde_json::Value> = checks
        .iter()
        .map(|c| serde_json::json!({"name":c.name,"status":c.status,"detail":c.detail}))
        .collect();
    if json {
        say(serde_json::json!({"type":"doctor","checks":json_checks,"ok":!any_fail}));
    } else {
        for c in &checks {
            say(format_args!("{} {} — {}", c.status, c.name, c.detail));
        }
    }
    if any_fail {
        EX_TOOL_MISSING
    } else {
        EX_OK
    }
}

fn cmd_status(project: &std::path::Path, json: bool, run: Option<i64>) -> i32 {
    let db = project.join(".nox").join("nox.db");
    if !db.exists() {
        out(
            json,
            serde_json::json!({"type":"status","state":"no_run","message":"no run"}),
            "no run",
        );
        return EX_OK;
    }
    match Store::open_readonly(&db) {
        Ok(store) => {
            let _ = run;
            if let Some(r) = exec::status(project) {
                return print_report(json, &r);
            }
            let events = store.event_count().unwrap_or(0);
            match planning::run_status(project) {
                Some((run_id, status, goal)) => out(
                    json,
                    serde_json::json!({"type":"status","state":"run","run_id":run_id,"status":status,"goal":goal,"events":events}),
                    &format!("run R{run_id}: {status} — {goal}"),
                ),
                None => out(
                    json,
                    serde_json::json!({"type":"status","state":"no_run","events":events,"db":db.display().to_string()}),
                    &format!("no run; events={events}"),
                ),
            }
            EX_OK
        }
        Err(e) => {
            out(
                json,
                serde_json::json!({"type":"error","code":e.code(),"message":e.to_string()}),
                &format!("{e}"),
            );
            EX_UNEXPECTED
        }
    }
}

// ---- helpers ----

fn git(dir: &std::path::Path, args: &[&str]) -> Option<String> {
    let out = SysCommand::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .ok()?;
    if out.status.success() {
        Some(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        None
    }
}

fn endpoint_reachable(endpoint: &str, timeout_s: u64) -> bool {
    if endpoint.is_empty() {
        return false;
    }
    let url = format!("{}/models", endpoint.trim_end_matches('/'));
    let agent = ureq::Agent::new_with_config(
        ureq::config::Config::builder()
            .timeout_global(Some(std::time::Duration::from_secs(timeout_s)))
            .build(),
    );
    agent.get(&url).call().map(|_| true).unwrap_or(false)
}
