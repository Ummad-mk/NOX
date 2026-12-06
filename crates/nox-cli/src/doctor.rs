//! `nox doctor` (spec 2.9, Phase 1 requirement 7).

use std::path::Path;
use std::time::Duration;

use crate::args::{Globals, EXIT_EXTERNAL, EXIT_OK, EXIT_VALIDATION};
use crate::sys;
use nox_runtime::config::load;
use nox_runtime::resources::free_ram_mb;
use nox_runtime::Store;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    Pass,
    Warn,
    Fail,
}

impl Status {
    fn as_str(self) -> &'static str {
        match self {
            Status::Pass => "pass",
            Status::Warn => "warn",
            Status::Fail => "fail",
        }
    }
}

struct Check {
    name: String,
    status: Status,
    detail: String,
}

pub fn run(globals: &Globals) -> i32 {
    let config = match load(&globals.project) {
        Ok(config) => config,
        Err(e) => {
            eprintln!("nox doctor: config error: {e}");
            return EXIT_VALIDATION;
        }
    };

    let mut checks = Vec::new();

    match sys::git_version() {
        Some(version) => checks.push(Check {
            name: "git".to_string(),
            status: Status::Pass,
            detail: version,
        }),
        None => checks.push(Check {
            name: "git".to_string(),
            status: Status::Fail,
            detail: "git not found on PATH".to_string(),
        }),
    }

    checks.push(if sys::is_git_repo(&globals.project) {
        Check {
            name: "git repo".to_string(),
            status: Status::Pass,
            detail: "project is a git work tree".to_string(),
        }
    } else {
        Check {
            name: "git repo".to_string(),
            status: Status::Fail,
            detail: "project is not a git repository".to_string(),
        }
    });

    match writable(&globals.project) {
        Ok(()) => checks.push(Check {
            name: ".nox writable".to_string(),
            status: Status::Pass,
            detail: ".nox/ write probe succeeded".to_string(),
        }),
        Err(e) => checks.push(Check {
            name: ".nox writable".to_string(),
            status: Status::Fail,
            detail: e,
        }),
    }

    match Store::probe_fts5() {
        Ok(()) => checks.push(Check {
            name: "fts5".to_string(),
            status: Status::Pass,
            detail: "SQLite FTS5 available".to_string(),
        }),
        Err(e) => checks.push(Check {
            name: "fts5".to_string(),
            status: Status::Fail,
            detail: format!("FTS5 unavailable: {e}"),
        }),
    }

    let min_ram = config.parallel.min_free_ram_mb;
    match free_ram_mb() {
        Some(mb) if mb >= min_ram => checks.push(Check {
            name: "free ram".to_string(),
            status: Status::Pass,
            detail: format!("{mb} MiB available (>= {min_ram})"),
        }),
        Some(mb) => checks.push(Check {
            name: "free ram".to_string(),
            status: Status::Warn,
            detail: format!("{mb} MiB available (< {min_ram})"),
        }),
        None => checks.push(Check {
            name: "free ram".to_string(),
            status: Status::Warn,
            detail: "not available on this platform".to_string(),
        }),
    }

    for model in &config.models.list {
        let name = format!("model {}", model.id);
        match sys::endpoint_addr(&model.endpoint) {
            Some((host, port)) => {
                if sys::tcp_reachable(&host, port, Duration::from_secs(2)) {
                    checks.push(Check {
                        name,
                        status: Status::Pass,
                        detail: format!("reachable at {}", model.endpoint),
                    });
                } else {
                    checks.push(Check {
                        name,
                        status: Status::Warn,
                        detail: format!("unreachable: {}", model.endpoint),
                    });
                }
            }
            None => checks.push(Check {
                name,
                status: Status::Warn,
                detail: format!("invalid endpoint: {}", model.endpoint),
            }),
        }
    }

    match sys::find_program(&config.executor.adapter) {
        Some(path) => checks.push(Check {
            name: "adapter".to_string(),
            status: Status::Pass,
            detail: path.display().to_string(),
        }),
        None => checks.push(Check {
            name: "adapter".to_string(),
            status: Status::Warn,
            detail: format!("adapter `{}` not found on PATH", config.executor.adapter),
        }),
    }

    let pass = checks.iter().filter(|c| c.status == Status::Pass).count();
    let warn = checks.iter().filter(|c| c.status == Status::Warn).count();
    let fail = checks.iter().filter(|c| c.status == Status::Fail).count();

    if globals.json {
        for check in &checks {
            println!(
                "{}",
                serde_json::json!({
                    "type": "check",
                    "name": check.name,
                    "status": check.status.as_str(),
                    "detail": check.detail,
                })
            );
        }
        println!(
            "{}",
            serde_json::json!({
                "type": "doctor",
                "pass": pass,
                "warn": warn,
                "fail": fail,
            })
        );
    } else {
        for check in &checks {
            println!(
                "{:<4} {} ({})",
                check.status.as_str().to_uppercase(),
                check.name,
                check.detail
            );
        }
        println!("doctor: {pass} pass, {warn} warn, {fail} fail");
    }

    if fail > 0 {
        EXIT_EXTERNAL
    } else {
        EXIT_OK
    }
}

fn writable(project: &Path) -> Result<(), String> {
    let dir = project.join(".nox");
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let probe = dir.join(format!(".write-probe-{}", std::process::id()));
    std::fs::write(&probe, b"ok").map_err(|e| format!("cannot write in .nox/: {e}"))?;
    std::fs::remove_file(&probe).map_err(|e| format!("cannot remove write probe: {e}"))?;
    Ok(())
}
