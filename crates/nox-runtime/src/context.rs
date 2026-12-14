//! Ladder R3 (spec 2.11.3): the wide context a task gets after its failure showed it lacked
//! something. Without the Phase 5 index it is built from what is known without one: the files the
//! failure names, the files the task's dependencies wrote, and the design's signatures for them
//! and for what the task's dependents rely on. Everything is read at the attempt's base commit,
//! so it is exactly what the agent's worktree holds.

use nox_core::globs::glob_match;
use nox_core::State;
use nox_protocol::Contract;
use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::Path;

/// Files shown per section.
const MAX_FILES: usize = 6;
/// A file longer than this is cut (the rest is counted, not shown).
const MAX_LINES: usize = 200;
/// A bigger file is not worth showing in a prompt.
const MAX_FILE_BYTES: usize = 64 * 1024;
/// All file text together; smaller files go first.
const BUDGET_BYTES: usize = 24 * 1024;

/// The "Wider context" block for `task_id`, or an empty string when there is nothing to add.
pub fn wide(
    root: &Path,
    base: &str,
    task_id: &str,
    state: &State,
    contracts: &[Contract],
    failure: &str,
) -> String {
    let Some(task) = state.tasks.get(task_id) else {
        return String::new();
    };
    let tracked = tracked_files(root, base);
    let named = named_files(failure, &tracked);
    let deps: Vec<_> = task
        .depends_on
        .iter()
        .filter_map(|d| state.tasks.get(d))
        .collect();
    let dep_files: Vec<String> = deps
        .iter()
        .flat_map(|d| d.files_write.iter())
        .filter(|w| !w.contains(['*', '?']) && tracked.contains(*w))
        .cloned()
        .collect();

    let mut shown: BTreeSet<String> = BTreeSet::new();
    let mut budget = BUDGET_BYTES;
    let mut out = String::new();
    for (title, wanted) in [
        ("Files named in the failure", named),
        ("Files written by the tasks you depend on", dep_files),
    ] {
        let mut loaded: Vec<(String, String)> = wanted
            .into_iter()
            .filter(|f| !shown.contains(f))
            .filter_map(|f| read_at(root, base, &f).map(|text| (f, text)))
            .collect();
        loaded.sort_by_key(|(_, text)| text.len());
        let mut section = String::new();
        for (file, text) in loaded.into_iter().take(MAX_FILES) {
            if text.len() > budget {
                continue;
            }
            budget -= text.len();
            let _ = writeln!(section, "`{file}`:\n\n```\n{}\n```\n", cut(&text));
            shown.insert(file);
        }
        if !section.is_empty() {
            let _ = writeln!(out, "### {title}\n\n{section}");
        }
    }

    // signatures: what the dependencies offer, and what the dependents expect this task to keep
    let dependents: Vec<_> = state
        .tasks
        .values()
        .filter(|u| u.depends_on.iter().any(|d| d == task_id))
        .collect();
    let offered = |owners: &[&nox_core::state::TaskState]| -> Vec<String> {
        contracts
            .iter()
            .filter(|c| {
                owners
                    .iter()
                    .any(|o| o.files_write.iter().any(|w| glob_match(w, &c.file)))
            })
            .map(|c| format!("- `{}`: `{}`", c.file, c.signature))
            .collect()
    };
    let you_use = offered(&deps);
    let others_use = if dependents.is_empty() {
        vec![]
    } else {
        offered(&[task])
    };
    for (title, lines) in [
        ("Interfaces of the tasks you depend on", you_use),
        ("Interfaces your dependents rely on (keep them)", others_use),
    ] {
        if !lines.is_empty() {
            let _ = writeln!(out, "### {title}\n\n{}\n", lines.join("\n"));
        }
    }
    if out.is_empty() {
        return out;
    }
    format!(
        "## Wider context\n\nEarlier attempts failed for lack of context, so here is more of it.\n\n{}",
        out.trim_end()
    )
}

/// Files of the commit `base`, as repo-relative paths with `/`.
fn tracked_files(root: &Path, base: &str) -> BTreeSet<String> {
    nox_exec::git::run(root, &["ls-tree", "-r", "--name-only", base])
        .ok()
        .filter(|o| o.ok())
        .map(|o| o.stdout.lines().map(str::to_string).collect())
        .unwrap_or_default()
}

fn read_at(root: &Path, base: &str, path: &str) -> Option<String> {
    let out = nox_exec::git::run(root, &["show", &format!("{base}:{path}")]).ok()?;
    (out.ok() && out.stdout.len() <= MAX_FILE_BYTES && !out.stdout.contains('\u{FFFD}'))
        .then_some(out.stdout)
}

fn cut(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() <= MAX_LINES {
        return text.trim_end().to_string();
    }
    format!(
        "{}\n... ({} more lines)",
        lines[..MAX_LINES].join("\n"),
        lines.len() - MAX_LINES
    )
}

/// The tracked files a failure message names: by repo path (`auth/hash.py`), or, for a language
/// that reports modules, by dotted module (`auth.hash`). A name must stand alone: `a.py` is not
/// found in `data.py` or `a.pyc`.
pub fn named_files(failure: &str, tracked: &BTreeSet<String>) -> Vec<String> {
    let text = failure.replace('\\', "/");
    tracked
        .iter()
        .filter(|f| {
            let stem = f.rsplit_once('.').map_or(f.as_str(), |(s, _)| s);
            mentions(&text, f) || (stem.contains('/') && mentions(&text, &stem.replace('/', ".")))
        })
        .cloned()
        .collect()
}

fn mentions(hay: &str, needle: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
    hay.match_indices(needle).any(|(i, m)| {
        let before = hay[..i].chars().next_back();
        let after = hay[i + m.len()..].chars().next();
        !before.is_some_and(word) && !after.is_some_and(word)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(list: &[&str]) -> BTreeSet<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_path_in_the_failure_names_its_file() {
        let t = files(&["auth/hash.py", "api/login.py", "a.py"]);
        let msg = "File \"auth/hash.py\", line 3, in hash_password\nNameError";
        assert_eq!(named_files(msg, &t), ["auth/hash.py"]);
    }

    #[test]
    fn a_windows_path_and_a_line_suffix_still_name_the_file() {
        let t = files(&["src/lib.rs"]);
        assert_eq!(
            named_files(r"error at C:\work\x\src\lib.rs:12:5", &t),
            ["src/lib.rs"]
        );
    }

    #[test]
    fn a_dotted_module_names_its_file() {
        let t = files(&["auth/hash.py", "auth/hashing.py"]);
        let msg = "ModuleNotFoundError: No module named 'auth.hash'";
        assert_eq!(named_files(msg, &t), ["auth/hash.py"]);
    }

    #[test]
    fn a_name_must_stand_alone() {
        let t = files(&["a.py", "util.py"]);
        assert!(named_files("data.py and a.pyc and xutil.py", &t).is_empty());
        assert_eq!(named_files("see a.py:4", &t), ["a.py"]);
    }

    fn repo(name: &str, files: &[(&str, String)]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("nox-ctx-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| {
            let ok = std::process::Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .output()
                .unwrap()
                .status
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q"]);
        for (path, text) in files {
            std::fs::write(dir.join(path), text).unwrap();
        }
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "init"]);
        dir
    }

    #[test]
    fn the_file_text_stays_inside_the_budget_smallest_files_first() {
        let big = |c: char, n: usize| c.to_string().repeat(n) + "\n";
        let dir = repo(
            "budget",
            &[
                ("a.txt", big('a', 10_000)),
                ("b.txt", big('b', 10_000)),
                ("c.txt", big('c', 10_000)),
            ],
        );
        let base = nox_exec::git::run(&dir, &["rev-parse", "HEAD"])
            .unwrap()
            .stdout;
        let mut state = State::new(1);
        let t = nox_core::state::TaskState::new(
            "T1",
            nox_protocol::TaskKind::Implement,
            "c",
            1,
            vec![],
        );
        state.tasks.insert("T1".into(), t);
        let out = wide(
            &dir,
            base.trim(),
            "T1",
            &state,
            &[],
            "errors in a.txt b.txt c.txt",
        );
        let _ = std::fs::remove_dir_all(&dir);
        assert!(out.contains("`a.txt`") && out.contains("`b.txt`"), "{out}");
        assert!(
            !out.contains("`c.txt`"),
            "30 KB does not fit 24 KB:\n{}",
            out.len()
        );
        assert!(out.len() < BUDGET_BYTES + 1024);
    }

    #[test]
    fn long_files_are_cut_and_the_rest_is_counted() {
        let text: String = (1..=250).map(|i| format!("line {i}\n")).collect();
        let cut = cut(&text);
        assert!(cut.ends_with("... (50 more lines)"));
        assert_eq!(cut.lines().count(), MAX_LINES + 1);
        assert_eq!(super::cut("one\ntwo\n"), "one\ntwo");
    }
}
