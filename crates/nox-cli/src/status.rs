//! `nox status` (spec 2.9): reads the DB and shows the latest run summary.

use crate::args::{Globals, EXIT_ERROR, EXIT_OK};
use nox_runtime::Store;

pub fn run(globals: &Globals, requested_run: Option<i64>) -> i32 {
    let nox_dir = globals.project.join(".nox");
    if !nox_dir.join("nox.db").exists() {
        return no_run(globals);
    }

    let store = match Store::open_read(&nox_dir) {
        Ok(store) => store,
        Err(e) => {
            eprintln!("nox status: {e}");
            return EXIT_ERROR;
        }
    };

    let run = match requested_run {
        Some(run_id) => store.run(run_id),
        None => store.latest_run(),
    };
    let run = match run {
        Ok(run) => run,
        Err(e) => {
            eprintln!("nox status: {e}");
            return EXIT_ERROR;
        }
    };

    let Some(run) = run else {
        return no_run(globals);
    };

    let counts = match store.task_status_counts(run.run_id) {
        Ok(counts) => counts,
        Err(e) => {
            eprintln!("nox status: {e}");
            return EXIT_ERROR;
        }
    };

    if globals.json {
        println!(
            "{}",
            serde_json::json!({
                "type": "status",
                "run": {
                    "run_id": run.run_id,
                    "goal": run.goal,
                    "status": run.status,
                    "created_at": run.created_at,
                    "integration_branch": run.integration_branch,
                },
                "tasks": counts,
            })
        );
    } else {
        println!("run R{}", run.run_id);
        println!("  status: {}", run.status.as_deref().unwrap_or("unknown"));
        if let Some(goal) = &run.goal {
            println!("  goal: {goal}");
        }
        if let Some(created) = &run.created_at {
            println!("  created: {created}");
        }
        if let Some(branch) = &run.integration_branch {
            println!("  integration: {branch}");
        }
        if counts.is_empty() {
            println!("  tasks: none");
        } else {
            let summary: Vec<String> = counts
                .iter()
                .map(|(status, count)| format!("{status}={count}"))
                .collect();
            println!("  tasks: {}", summary.join(" "));
        }
    }
    EXIT_OK
}

fn no_run(globals: &Globals) -> i32 {
    if globals.json {
        println!("{}", serde_json::json!({"type": "status", "run": null}));
    } else {
        println!("no run");
    }
    EXIT_OK
}
