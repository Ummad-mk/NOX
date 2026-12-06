//! NOX command-line interface (binary `nox`).

mod args;
mod doctor;
mod init;
mod status;
mod sys;

use args::{Command, Globals, EXIT_OK, EXIT_USAGE};

fn main() {
    std::process::exit(run());
}

fn run() -> i32 {
    let parsed = args::parse(std::env::args().skip(1).collect());
    let (globals, command) = match parsed {
        Ok(parsed) => parsed,
        Err(e) => {
            eprintln!("nox: {e}");
            return EXIT_USAGE;
        }
    };

    if globals.verbose > 0 {
        eprintln!(
            "nox: project={} json={} verbose={}",
            globals.project.display(),
            globals.json,
            globals.verbose
        );
    }

    match command {
        Command::Init { git_init } => init::run(&globals, git_init),
        Command::Doctor => doctor::run(&globals),
        Command::Status { run } => status::run(&globals, run),
        Command::Version => version(&globals),
        Command::Help => {
            print_help();
            EXIT_OK
        }
    }
}

fn version(globals: &Globals) -> i32 {
    let version = env!("CARGO_PKG_VERSION");
    if globals.json {
        println!(
            "{}",
            serde_json::json!({"type": "version", "version": version})
        );
    } else {
        println!("nox {version}");
    }
    EXIT_OK
}

fn print_help() {
    let version = env!("CARGO_PKG_VERSION");
    println!("nox {version} — local-first AI engineering orchestrator");
    println!();
    println!("usage: nox [--project DIR] [--json] [-v|-vv] [--no-color] <command>");
    println!();
    println!("commands:");
    println!("  init [--git-init]   create .nox/, nox.toml, .gitignore and the database");
    println!("  doctor              check git, project, storage, RAM, model endpoints and adapter");
    println!("  status [--run ID]   show the latest run summary (reads the DB)");
    println!("  version             print the version");
    println!();
    println!("exit codes: 0 ok, 1 error, 2 usage, 3 validation, 6 external tool missing");
}
