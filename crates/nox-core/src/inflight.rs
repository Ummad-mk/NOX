//! The in-flight rule (NOX spec 8.4 step 4, 8.10 item 3): a task that reads a file another active
//! task is writing gets that file's contract signatures, never its body. Pure.

use crate::globs::glob_match;
use crate::state::State;
use nox_protocol::Contract;
use std::collections::BTreeMap;

/// A file being rewritten by another task, and the design's signatures for it (maybe none).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interface {
    pub file: String,
    pub signatures: Vec<String>,
}

/// Files `task_id` reads that an active task `U ≠ T` writes, sorted by path. A read glob is
/// answered through the contracts whose file it matches; a plain path is listed even without one.
pub fn interfaces(state: &State, task_id: &str, contracts: &[Contract]) -> Vec<Interface> {
    let Some(me) = state.tasks.get(task_id) else {
        return vec![];
    };
    let writers: Vec<&String> = state
        .tasks
        .values()
        .filter(|u| u.id != task_id && u.is_active())
        .flat_map(|u| &u.files_write)
        .collect();
    let written = |file: &str| writers.iter().any(|w| glob_match(w, file));
    let mut out: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for r in me.files_read.iter().filter(|r| !r.contains(['*', '?'])) {
        if written(r) {
            out.entry(r).or_default();
        }
    }
    for c in contracts {
        if me.files_read.iter().any(|r| glob_match(r, &c.file)) && written(&c.file) {
            out.entry(&c.file).or_default().push(c.signature.clone());
        }
    }
    out.into_iter()
        .map(|(file, signatures)| Interface {
            file: file.to_string(),
            signatures,
        })
        .collect()
}
