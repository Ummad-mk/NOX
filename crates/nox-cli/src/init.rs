//! `nox init` (spec 2.9).

use std::path::Path;

use crate::args::{Globals, EXIT_ERROR, EXIT_EXTERNAL, EXIT_OK, EXIT_USAGE};
use crate::sys;
use nox_runtime::config::DEFAULT_TOML;
use nox_runtime::Store;

pub fn run(globals: &Globals, git_init: bool) -> i32 {
    let project = &globals.project;
    if !project.is_dir() {
        eprintln!(
            "nox init: project directory not found: {}",
            project.display()
        );
        return EXIT_USAGE;
    }
    let nox_dir = project.join(".nox");
    if let Err(e) = std::fs::create_dir_all(nox_dir.join("artifacts")) {
        eprintln!("nox init: cannot create {}: {e}", nox_dir.display());
        return EXIT_ERROR;
    }

    let toml_path = project.join("nox.toml");
    let toml_status = if toml_path.exists() {
        "exists"
    } else {
        match std::fs::write(&toml_path, DEFAULT_TOML) {
            Ok(()) => "written",
            Err(e) => {
                eprintln!("nox init: cannot write {}: {e}", toml_path.display());
                return EXIT_ERROR;
            }
        }
    };

    let gitignore_status = match ensure_gitignore(project) {
        Ok(status) => status,
        Err(e) => {
            eprintln!("nox init: cannot update .gitignore: {e}");
            return EXIT_ERROR;
        }
    };

    let db_existed = nox_dir.join("nox.db").exists();
    let schema_version = match Store::open_write(&nox_dir) {
        Ok(store) => store.schema_version().unwrap_or(0),
        Err(e) => {
            eprintln!("nox init: cannot create database: {e}");
            return EXIT_ERROR;
        }
    };
    let db_status = if db_existed { "existing" } else { "created" };

    let git = sys::git_version();
    let mut repo = sys::is_git_repo(project);
    let mut git_error: Option<String> = None;
    if !repo && git_init {
        if git.is_some() {
            match sys::git_init(project) {
                Ok(()) => repo = sys::is_git_repo(project),
                Err(e) => git_error = Some(e),
            }
        } else {
            git_error = Some("git is not installed".to_string());
        }
    }

    if globals.json {
        println!(
            "{}",
            serde_json::json!({
                "type": "init",
                "project": project.display().to_string(),
                "nox_dir": nox_dir.display().to_string(),
                "nox_toml": toml_status,
                "gitignore": gitignore_status,
                "database": db_status,
                "schema_version": schema_version,
                "git": {
                    "present": git.is_some(),
                    "version": git,
                    "repo": repo,
                    "error": git_error,
                },
            })
        );
    } else {
        println!("initialized {}", nox_dir.display());
        println!("nox.toml: {toml_status}");
        println!(".gitignore: {gitignore_status}");
        println!("database: {db_status} (schema v{schema_version})");
        match &git {
            Some(version) => println!("git: {version}"),
            None => println!("git: not found"),
        }
        println!("git repo: {}", if repo { "yes" } else { "no" });
        if let Some(error) = &git_error {
            eprintln!("nox init: {error}");
        } else if !repo && git.is_some() {
            eprintln!("warning: not a git repository (run `git init` or `nox init --git-init`)");
        }
    }

    if git.is_none() || git_error.is_some() {
        if git.is_none() {
            return EXIT_EXTERNAL;
        }
        return EXIT_ERROR;
    }
    EXIT_OK
}

fn ensure_gitignore(project: &Path) -> std::io::Result<&'static str> {
    let path = project.join(".gitignore");
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            if text.lines().any(|line| line.trim() == ".nox/") {
                Ok("unchanged")
            } else {
                let mut next = text;
                if !next.is_empty() && !next.ends_with('\n') {
                    next.push('\n');
                }
                next.push_str(".nox/\n");
                std::fs::write(&path, next)?;
                Ok("updated")
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            std::fs::write(&path, ".nox/\n")?;
            Ok("created")
        }
        Err(e) => Err(e),
    }
}
