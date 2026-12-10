//! Scaffold provisioning against a project that already holds the scaffold files.

use nox_exec::{git, provision};
use nox_protocol::Design;
use std::path::{Path, PathBuf};

const AUTHOR: &str = "User <user@localhost>";

fn design() -> Design {
    let reply =
        include_str!("../../../tests/fixtures/phase3/design_reply.md").replace("\r\n", "\n");
    let json = reply
        .split_once("```json\n")
        .and_then(|(_, rest)| rest.split_once("\n```"))
        .map(|(j, _)| j)
        .expect("fixture has a json block");
    serde_json::from_str(json).expect("fixture design parses")
}

fn repo(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nox-prov-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dir = std::fs::canonicalize(&dir).unwrap();
    git::init(&dir, "main").unwrap();
    std::fs::write(dir.join(".gitignore"), ".nox/\n").unwrap();
    dir
}

fn set_autocrlf(dir: &Path, value: &str) {
    let st = std::process::Command::new("git")
        .args(["config", "core.autocrlf", value])
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(st.success());
}

fn write(dir: &Path, rel: &str, content: &str) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, content).unwrap();
}

/// The project already has every scaffold file with the planned content (e.g. a second run on a
/// project that merged the first run's scaffold): nothing to write, and provisioning still succeeds.
#[test]
fn scaffold_already_in_the_project_is_not_an_error() {
    for autocrlf in ["false", "true"] {
        same_scaffold(autocrlf);
    }
}

fn same_scaffold(autocrlf: &str) {
    let d = design();
    let root = repo(&format!("same-{autocrlf}"));
    // `true` is the Git for Windows default: the worktree then holds CRLF copies of LF blobs
    set_autocrlf(&root, autocrlf);
    for (rel, content) in provision::scaffold_files(&d) {
        write(&root, &rel, &content);
    }
    git::commit_all(&root, "c0", Some(AUTHOR)).unwrap();
    let p = provision::provision_integration(&root, 1, "HEAD", &d);
    let p = p.unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(p.files.len(), provision::scaffold_files(&d).len());
    // resuming finds the same scaffold commit instead of failing or adding a second one
    let again = provision::provision_integration(&root, 1, "HEAD", &d).unwrap();
    assert_eq!(again.commit, p.commit);
    let _ = std::fs::remove_dir_all(&root);
}
