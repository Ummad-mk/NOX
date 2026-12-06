//! Argument parsing and exit codes (spec 2.9).

use std::path::PathBuf;

pub const EXIT_OK: i32 = 0;
pub const EXIT_ERROR: i32 = 1;
pub const EXIT_USAGE: i32 = 2;
pub const EXIT_VALIDATION: i32 = 3;
pub const EXIT_EXTERNAL: i32 = 6;

#[derive(Debug, Clone)]
pub struct Globals {
    pub project: PathBuf,
    pub json: bool,
    pub verbose: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Init { git_init: bool },
    Doctor,
    Status { run: Option<i64> },
    Version,
    Help,
}

pub fn parse(args: Vec<String>) -> Result<(Globals, Command), String> {
    let mut project = std::env::current_dir().map_err(|e| format!("cannot read cwd: {e}"))?;
    let mut json = false;
    let mut verbose = 0u8;
    let mut command: Option<String> = None;
    let mut rest: Vec<String> = Vec::new();

    // Global flags may appear before or after the command.
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--json" => json = true,
            "-v" => verbose += 1,
            "-vv" => verbose += 2,
            "--no-color" => {}
            "--project" => {
                let value = iter.next().ok_or("--project needs a directory")?;
                project = PathBuf::from(value);
            }
            other if other.starts_with("--project=") => {
                project = PathBuf::from(&other["--project=".len()..]);
            }
            _ if command.is_some() => rest.push(arg),
            "--help" | "-h" => command = Some("help".to_string()),
            "--version" | "-V" => command = Some("version".to_string()),
            other if other.starts_with('-') => {
                return Err(format!("unknown flag `{other}`"));
            }
            other => command = Some(other.to_string()),
        }
    }

    let command = match command.as_deref() {
        None | Some("help") => Command::Help,
        Some("version") => Command::Version,
        Some("init") => {
            let mut git_init = false;
            for arg in &rest {
                match arg.as_str() {
                    "--git-init" => git_init = true,
                    other => return Err(format!("unknown flag `{other}` for init")),
                }
            }
            Command::Init { git_init }
        }
        Some("doctor") => {
            if !rest.is_empty() {
                return Err(format!("unexpected argument `{}` for doctor", rest[0]));
            }
            Command::Doctor
        }
        Some("status") => {
            let mut run = None;
            let mut it = rest.iter();
            while let Some(arg) = it.next() {
                match arg.as_str() {
                    "--run" => {
                        let value = it.next().ok_or("--run needs a run id")?;
                        run = Some(
                            value
                                .parse::<i64>()
                                .map_err(|_| format!("invalid run id `{value}`"))?,
                        );
                    }
                    other => return Err(format!("unknown flag `{other}` for status")),
                }
            }
            Command::Status { run }
        }
        Some(other) => return Err(format!("unknown command `{other}`")),
    };

    Ok((
        Globals {
            project,
            json,
            verbose,
        },
        command,
    ))
}
