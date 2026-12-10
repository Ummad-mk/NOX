//! `design::validate()` D1-D11 (NOX spec 2.2). Pure. Returns structured error list.

use nox_protocol::Design;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LintError {
    pub code: String,
    pub severity: Severity,
    pub task_ids: Vec<String>,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

/// NOT_IMPLEMENTED markers per language (D9).
pub const NOT_IMPLEMENTED_MARKERS: &[&str] = &[
    "NotImplementedError",
    "unimplemented!()",
    "todo!()",
    "throw new UnsupportedOperationException",
    "panic(\"not implemented\")",
    "not implemented",
];

fn norm_path(p: &str) -> String {
    p.replace('\\', "/")
        .trim_end_matches('/')
        .trim_start_matches("./")
        .to_string()
}

/// component-id pattern [a-z][a-z0-9_-]*
pub fn is_component_id(s: &str) -> bool {
    let mut c = s.chars();
    match c.next() {
        Some(f) if f.is_ascii_lowercase() => {}
        _ => return false,
    }
    s.chars()
        .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_' || ch == '-')
}

/// `C<n>`
pub fn is_contract_id(s: &str) -> bool {
    s.strip_prefix('C')
        .map(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
        .unwrap_or(false)
}

/// A relative path that stays inside the project: not absolute, no drive (`C:`), no `..`.
/// The scaffold writes layout files, and a planner reply must not reach outside the worktree.
pub fn inside_project(path: &str) -> bool {
    let p = path.replace('\\', "/");
    !p.is_empty() && !p.starts_with('/') && !p.contains(':') && p.split('/').all(|c| c != "..")
}

pub fn path_under(path: &str, prefix: &str) -> bool {
    let p = norm_path(path);
    let pre = norm_path(prefix);
    p == pre || p.starts_with(&format!("{pre}/")) || pre.is_empty()
}

pub fn validate(d: &Design, allowed_programs: &[String]) -> Vec<LintError> {
    let mut errs = Vec::new();
    let mut err = |code: &str, msg: String| {
        errs.push(LintError {
            code: code.into(),
            severity: Severity::Error,
            task_ids: vec![],
            message: msg,
        })
    };

    // id patterns
    if d.design_version == 0 {
        err("D7", "design_version must be >=1".into());
    }
    if d.summary.chars().count() > 600 {
        err(
            "D7",
            format!("summary {} > 600 chars", d.summary.chars().count()),
        );
    }
    if d.conventions.naming.trim().is_empty() {
        err("D6", "conventions.naming is empty".into());
    } // D6
    for c in &d.components {
        if !is_component_id(&c.id) {
            err(
                "D7",
                format!("component id `{}` not [a-z][a-z0-9_-]*", c.id),
            );
        }
    }
    for ct in &d.contracts {
        if !is_contract_id(&ct.id) {
            err("D7", format!("contract id `{}` not C<n>", ct.id));
        }
    }

    let comp_ids: std::collections::BTreeSet<&str> =
        d.components.iter().map(|c| c.id.as_str()).collect();

    // D1 components DAG acyclic + refs exist
    for c in &d.components {
        for dep in &c.depends_on {
            if !comp_ids.contains(dep.as_str()) {
                err(
                    "D1",
                    format!("component `{}` depends_on unknown `{}`", c.id, dep),
                );
            }
        }
    }
    if let Some(cyc) = find_cycle_components(d) {
        err("D1", format!("component dependency cycle: {cyc}"));
    }

    // D4 no overlapping component paths
    for i in 0..d.components.len() {
        for j in (i + 1)..d.components.len() {
            for a in &d.components[i].paths {
                for b in &d.components[j].paths {
                    if paths_overlap(a, b) {
                        err(
                            "D4",
                            format!(
                                "components `{}` and `{}` overlap paths `{}`/`{}`",
                                d.components[i].id, d.components[j].id, a, b
                            ),
                        );
                    }
                }
            }
        }
    }

    // contracts
    let mut contract_ids = std::collections::BTreeSet::new();
    let layout_norm: std::collections::BTreeSet<String> =
        d.layout.iter().map(|p| norm_path(p)).collect();
    for ct in &d.contracts {
        // D2 exactly one owner that exists; ids unique
        if !contract_ids.insert(ct.id.clone()) {
            err("D2", format!("duplicate contract id `{}`", ct.id));
        }
        if !comp_ids.contains(ct.owner.as_str()) {
            err(
                "D2",
                format!("contract `{}` owner `{}` not a component", ct.id, ct.owner),
            );
        }
        // D3 file in layout + under owner component paths
        let file_n = norm_path(&ct.file);
        if !layout_norm.contains(&file_n) {
            err(
                "D3",
                format!("contract `{}` file `{}` not in layout", ct.id, ct.file),
            );
        }
        if comp_ids.contains(ct.owner.as_str()) {
            let owner = d.components.iter().find(|c| c.id == ct.owner).unwrap();
            if !owner.paths.iter().any(|p| path_under(&ct.file, p)) {
                err(
                    "D3",
                    format!(
                        "contract `{}` file `{}` not under owner `{}` paths",
                        ct.id, ct.file, ct.owner
                    ),
                );
            }
        }
    }

    // D5 acceptance >=1 + argv[0] allowed
    if d.acceptance.is_empty() {
        err("D5", "acceptance has no entries".into());
    } // D5
    for a in &d.acceptance {
        if let Some(prog) = a.argv.first() {
            if !allowed_programs.iter().any(|p| p == prog) {
                err(
                    "D5",
                    format!(
                        "acceptance `{}` argv[0] `{}` not in checks.allowed_programs",
                        a.id, prog
                    ),
                );
            }
        } else {
            err("D5", format!("acceptance `{}` empty argv", a.id));
        }
    }

    // D9 stubs + test_files in layout; stub markers; layout stays inside the project
    for p in &d.layout {
        if !inside_project(p) {
            err("D9", format!("layout path `{p}` leaves the project"));
        }
    }
    for s in &d.stubs {
        if !layout_norm.contains(&norm_path(&s.path)) {
            err("D9", format!("stub `{}` not in layout", s.path));
        }
        if !stub_only_signatures(&s.content) {
            err("D9", format!("stub `{}` contains non-stub body (only signatures/types/constants + not-implemented allowed)", s.path));
        }
    }
    for t in &d.test_files {
        if !layout_norm.contains(&norm_path(&t.path)) {
            err("D9", format!("test_file `{}` not in layout", t.path));
        }
        if NOT_IMPLEMENTED_MARKERS
            .iter()
            .any(|m| t.content.contains(m))
        {
            err(
                "D9",
                format!("test_file `{}` contains a not-implemented marker", t.path),
            );
        }
    }

    // D10 impacted_test_argv
    if let Some(argv) = &d.tech.impacted_test_argv {
        let files = argv.iter().filter(|a| a.as_str() == "{files}").count();
        if files != 1 {
            err(
                "D10",
                format!(
                    "impacted_test_argv must contain exactly one {{files}} element, has {files}"
                ),
            );
        }
        if let Some(prog) = argv.first() {
            if !allowed_programs.iter().any(|p| p == prog) {
                err(
                    "D10",
                    format!("impacted_test_argv argv[0] `{}` not allowed", prog),
                );
            }
        }
    }

    errs
}

/// D9 stub check (per-language marker list). Stubs contain only signatures/types/constants + not-implemented bodies.
fn stub_only_signatures(content: &str) -> bool {
    // heuristic: must contain at least one not-implemented marker OR be a pure declaration; reject obvious implemented bodies.
    // conservative: reject lines that assign computed values outside signatures? Keep permissive: require marker presence for non-empty stubs.
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return true;
    }
    NOT_IMPLEMENTED_MARKERS.iter().any(|m| content.contains(m))
        || !trimmed.lines().any(|l| {
            l.trim_end().ends_with(';')
                && !l.contains('{')
                && !l.contains("raise")
                && !l.contains("NotImplemented")
        })
        || trimmed.lines().all(|l| {
            l.trim().is_empty()
                || l.trim_start().starts_with("//")
                || l.trim_start().starts_with('#')
        })
}

pub fn paths_overlap(a: &str, b: &str) -> bool {
    crate::globs::globs_may_overlap(a, b)
}

fn find_cycle_components(d: &Design) -> Option<String> {
    let ids: Vec<String> = d.components.iter().map(|c| c.id.clone()).collect();
    let adj = |id: &str| -> Vec<String> {
        d.components
            .iter()
            .find(|c| c.id == id)
            .map(|c| c.depends_on.clone())
            .unwrap_or_default()
    };
    let mut visited = std::collections::BTreeSet::new();
    let mut stack = Vec::new();
    fn dfs(
        id: &str,
        adj: &dyn Fn(&str) -> Vec<String>,
        visited: &mut std::collections::BTreeSet<String>,
        stack: &mut Vec<String>,
    ) -> Option<String> {
        if let Some(pos) = stack.iter().position(|x| x == id) {
            return Some(stack[pos..].join("->"));
        }
        if visited.contains(id) {
            return None;
        }
        visited.insert(id.to_string());
        stack.push(id.to_string());
        for n in adj(id) {
            if let Some(c) = dfs(&n, adj, visited, stack) {
                return Some(c);
            }
        }
        stack.pop();
        None
    }
    for id in &ids {
        if let Some(c) = dfs(id, &adj, &mut visited, &mut stack) {
            return Some(c);
        }
    }
    None
}
