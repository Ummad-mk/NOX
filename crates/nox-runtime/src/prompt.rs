//! Task prompt handed to the coding agent: the card rendered as Markdown, optionally preceded by a
//! subagent charter. The agent works inside its own worktree and may only write `files_write`.

use nox_core::inflight::Interface;
use nox_protocol::{Check, TaskCard};
use std::fmt::Write;

pub fn render_task_prompt(
    card: &TaskCard,
    charter: Option<&str>,
    context: Option<&str>,
    in_flight: &[Interface],
) -> String {
    let mut s = String::new();
    if let Some(c) = charter {
        let _ = writeln!(s, "{}\n\n---\n", c.trim());
    }
    let _ = writeln!(s, "# Task {}: {}\n", card.id, card.title);
    let _ = writeln!(s, "{}\n", card.goal);
    if let Some(ctx) = context {
        let _ = writeln!(s, "## Project context\n\n{}\n", ctx.trim());
    }
    section(&mut s, "Steps", &card.steps);
    let _ = writeln!(
        s,
        "## Files you may change\n\nOnly these paths/globs; any other change rejects the attempt:\n"
    );
    for f in &card.files_write {
        let _ = writeln!(s, "- `{f}`");
    }
    s.push('\n');
    if !card.files_read.is_empty() {
        let _ = writeln!(s, "## Files to read first\n");
        for f in &card.files_read {
            let _ = writeln!(s, "- `{f}`");
        }
        s.push('\n');
    }
    if !in_flight.is_empty() {
        let _ = writeln!(
            s,
            "## Being rewritten by other tasks right now\n\n\
             Do not read or rely on the current body of these files. The design fixes their \
             interfaces; use only these signatures:\n"
        );
        for i in in_flight {
            let _ = writeln!(s, "- `{}`", i.file);
            for sig in &i.signatures {
                let _ = writeln!(s, "  - `{sig}`");
            }
        }
        s.push('\n');
    }
    section(&mut s, "Boundaries", &card.boundaries);
    section(&mut s, "Hints", &card.hints);
    section(&mut s, "Pitfalls", &card.pitfalls);
    if !card.examples.is_empty() {
        let _ = writeln!(s, "## Examples\n");
        for e in &card.examples {
            let _ = writeln!(s, "- input: `{}` → output: `{}`", e.input, e.output);
        }
        s.push('\n');
    }
    if !card.checks.is_empty() {
        let _ = writeln!(s, "## How your work is verified\n");
        for c in &card.checks {
            match c {
                Check::Command { argv, cwd, .. } => {
                    let _ = writeln!(s, "- `{}` (in `{cwd}`)", argv.join(" "));
                }
                Check::FileExists { path, .. } => {
                    let _ = writeln!(s, "- file `{path}` exists");
                }
                Check::Signature { contract, .. } => {
                    let _ = writeln!(s, "- contract `{contract}` signature matches");
                }
            }
        }
        s.push('\n');
    }
    let _ = writeln!(
        s,
        "Edit the files directly in the current directory. Do not commit, do not create branches, \
         do not touch files outside the list above. NOX commits, verifies and merges your work."
    );
    s
}

fn section(s: &mut String, title: &str, items: &[String]) {
    if items.is_empty() {
        return;
    }
    let _ = writeln!(s, "## {title}\n");
    for i in items {
        let _ = writeln!(s, "- {i}");
    }
    s.push('\n');
}
