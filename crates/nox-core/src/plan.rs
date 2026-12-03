//! `plan::lint()` P1-P11 (NOX spec 2.3.4). Pure. Returns {code,severity,task_ids,message}.

use crate::design::{path_under, LintError, Severity};
use nox_protocol::{Check, Design, OracleTier, Plan, TaskCard, TaskKind};

pub const LOCKFILE_MANIFESTS: &[&str] = &[
    "Cargo.toml",
    "Cargo.lock",
    "package.json",
    "package-lock.json",
    "pnpm-lock.yaml",
    "yarn.lock",
    "requirements.txt",
    "pyproject.toml",
    "poetry.lock",
    "uv.lock",
    "Pipfile",
    "Pipfile.lock",
    "go.mod",
    "go.sum",
    "pom.xml",
    "build.gradle",
    "gradle.lockfile",
    "composer.json",
    "composer.lock",
    "Gemfile",
    "Gemfile.lock",
    "package.yaml",
];

#[derive(Clone, Copy, Debug)]
pub struct LintConfig {
    pub max_dependency_depth: u32,
    pub max_tasks: u32,
    /// P9 smallest target model effective ctx; warning only before models configured
    pub min_effective_ctx: Option<u64>,
    pub allowed_programs: fn() -> Vec<String>,
}

impl Default for LintConfig {
    fn default() -> Self {
        Self {
            max_dependency_depth: 40,
            max_tasks: 400,
            min_effective_ctx: None,
            allowed_programs: || vec![],
        }
    }
}

pub fn lint(
    plan: &Plan,
    design: &Design,
    cfg: &LintConfig,
    allowed_programs: &[String],
) -> Vec<LintError> {
    let mut errs = Vec::new();

    let tasks = &plan.tasks;
    let ids: std::collections::BTreeSet<&str> = tasks.iter().map(|t| t.id.as_str()).collect();

    // P1 schema validation (caller validates JSON schema; here structural sanity)
    if tasks.is_empty() {
        errs.push(LintError {
            code: "P1".into(),
            severity: Severity::Error,
            task_ids: vec![],
            message: "plan has no tasks".into(),
        });
    }
    // P2 ids unique; refs exist; no self-ref
    let mut seen = std::collections::BTreeSet::new();
    for t in tasks {
        if !seen.insert(t.id.clone()) {
            errs.push(LintError {
                code: "P2".into(),
                severity: Severity::Error,
                task_ids: vec![t.id.clone()],
                message: format!("duplicate task id `{}`", t.id),
            });
        }
        for d in &t.depends_on {
            if d == &t.id {
                errs.push(LintError {
                    code: "P2".into(),
                    severity: Severity::Error,
                    task_ids: vec![t.id.clone()],
                    message: "self-reference in depends_on".into(),
                });
            }
            if !ids.contains(d.as_str()) {
                errs.push(LintError {
                    code: "P2".into(),
                    severity: Severity::Error,
                    task_ids: vec![t.id.clone()],
                    message: format!("depends_on unknown `{d}`"),
                });
            }
        }
        for c in &t.conflicts_with {
            if c == &t.id {
                errs.push(LintError {
                    code: "P2".into(),
                    severity: Severity::Error,
                    task_ids: vec![t.id.clone()],
                    message: "self-reference in conflicts_with".into(),
                });
            }
            if !ids.contains(c.as_str()) {
                errs.push(LintError {
                    code: "P2".into(),
                    severity: Severity::Error,
                    task_ids: vec![t.id.clone()],
                    message: format!("conflicts_with unknown `{c}`"),
                });
            }
        }
    }
    // P3 acyclic
    if let Some(cyc) = find_cycle(tasks) {
        errs.push(LintError {
            code: "P3".into(),
            severity: Severity::Error,
            task_ids: vec![],
            message: format!("dependency cycle: {cyc}"),
        });
    }
    // P10 depth + max tasks
    if tasks.len() as u32 > cfg.max_tasks {
        errs.push(LintError {
            code: "P10".into(),
            severity: Severity::Error,
            task_ids: vec![],
            message: format!("{} tasks > max_tasks {}", tasks.len(), cfg.max_tasks),
        });
    }
    let depth = max_chain_depth(tasks);
    if depth > cfg.max_dependency_depth {
        errs.push(LintError {
            code: "P10".into(),
            severity: Severity::Error,
            task_ids: vec![],
            message: format!(
                "dependency depth {depth} > max {}",
                cfg.max_dependency_depth
            ),
        });
    }

    // P4 every task exactly one group; groups' tasks exist
    let mut group_of: std::collections::BTreeMap<&str, &str> = std::collections::BTreeMap::new();
    for g in &plan.groups {
        for t in &g.task_ids {
            if !ids.contains(t.as_str()) {
                errs.push(LintError {
                    code: "P4".into(),
                    severity: Severity::Error,
                    task_ids: vec![t.clone()],
                    message: format!("group `{}` references unknown task `{t}`", g.id),
                });
            }
            if let Some(prev) = group_of.insert(t.as_str(), g.id.as_str()) {
                errs.push(LintError {
                    code: "P4".into(),
                    severity: Severity::Error,
                    task_ids: vec![t.clone()],
                    message: format!("task `{t}` in groups `{prev}` and `{}`", g.id),
                });
            }
        }
    }
    for t in tasks {
        if !group_of.contains_key(t.id.as_str()) {
            errs.push(LintError {
                code: "P4".into(),
                severity: Severity::Error,
                task_ids: vec![t.id.clone()],
                message: format!("task `{}` not in any group", t.id),
            });
        }
    }

    // P5 contracts exist in design
    let design_contracts: std::collections::BTreeSet<&str> =
        design.contracts.iter().map(|c| c.id.as_str()).collect();
    for t in tasks {
        for c in &t.contracts {
            if !design_contracts.contains(c.as_str()) {
                errs.push(LintError {
                    code: "P5".into(),
                    severity: Severity::Error,
                    task_ids: vec![t.id.clone()],
                    message: format!("contract `{c}` not in design"),
                });
            }
        }
    }

    // P6 coverage: every component >=1 task writing under its paths; every contract target of >=1 implement task
    for comp in &design.components {
        let has = tasks.iter().any(|t| {
            t.files_write.iter().any(|w| {
                path_under(w, comp_path_prefix(w)) && comp.paths.iter().any(|cp| path_under(w, cp))
            })
        });
        // simpler: any write path under component paths
        let has2 = tasks.iter().any(|t| {
            t.files_write
                .iter()
                .any(|w| comp.paths.iter().any(|cp| path_under(w, cp)))
        });
        if !has && !has2 {
            errs.push(LintError {
                code: "P6".into(),
                severity: Severity::Error,
                task_ids: vec![],
                message: format!(
                    "component `{}` has no task writing under its paths",
                    comp.id
                ),
            });
        }
    }
    for ct in &design.contracts {
        let targeted = tasks
            .iter()
            .any(|t| t.kind == TaskKind::Implement && t.contracts.iter().any(|c| c == &ct.id));
        if !targeted {
            errs.push(LintError {
                code: "P6".into(),
                severity: Severity::Error,
                task_ids: vec![ct.id.clone()],
                message: format!("contract `{}` not targeted by any implement task", ct.id),
            });
        }
    }

    // P7 write-set disjointness for independent tasks (no dep path), unless shared lock or conflicts_with edge
    let n = tasks.len();
    for i in 0..n {
        for j in (i + 1)..n {
            let a = &tasks[i];
            let b = &tasks[j];
            if dependency_path(a, b, tasks) || dependency_path(b, a, tasks) {
                continue;
            } // serialized by deps
            if shares_lock(a, b) {
                continue;
            }
            if a.conflicts_with.iter().any(|x| x == &b.id)
                || b.conflicts_with.iter().any(|x| x == &a.id)
            {
                continue;
            }
            for wa in &a.files_write {
                for wb in &b.files_write {
                    if crate::globs::globs_may_overlap(wa, wb) {
                        errs.push(LintError {
                            code: "P7_WRITE_OVERLAP".into(),
                            severity: Severity::Error,
                            task_ids: vec![a.id.clone(), b.id.clone()],
                            message: format!(
                                "`{}` and `{}` write-sets overlap `{wa}`/`{wb}`",
                                a.id, b.id
                            ),
                        });
                    }
                }
            }
        }
    }

    // P8 implement tasks >=1 command check tier>=O3; argv[0] allowed
    for t in tasks {
        if t.kind == TaskKind::Implement {
            let ok = t
                .checks
                .iter()
                .any(|c| matches!(c, Check::Command { tier, .. } if *tier >= OracleTier::O3));
            if !ok {
                errs.push(LintError {
                    code: "P8".into(),
                    severity: Severity::Error,
                    task_ids: vec![t.id.clone()],
                    message: format!(
                        "implement task `{}` has no command check with tier >= O3",
                        t.id
                    ),
                });
            }
        }
        for c in &t.checks {
            check_argv_allowed(c, allowed_programs, t, &mut errs);
        }
    }

    // P9 est_context_tokens <= 70% smallest effective ctx (warning only)
    if let Some(ctx) = cfg.min_effective_ctx {
        let cap = (ctx as f64 * 0.7) as u64;
        for t in tasks {
            if t.est_context_tokens > cap {
                errs.push(LintError {
                    code: "P9".into(),
                    severity: Severity::Warning,
                    task_ids: vec![t.id.clone()],
                    message: format!(
                        "est_context_tokens {} > 70% of effective_ctx {}",
                        t.est_context_tokens, ctx
                    ),
                });
            }
        }
    }

    // P11 lockfile/manifest in files_write must declare file:<name> lock (auto-add + warning)
    for t in tasks {
        for w in &t.files_write {
            let base = w.rsplit('/').next().unwrap_or(w);
            if LOCKFILE_MANIFESTS.iter().any(|m| *m == base || *m == w) {
                let lock = format!("file:{base}");
                if !t
                    .locks
                    .iter()
                    .any(|l| l == &lock || l == &format!("file:{w}"))
                {
                    errs.push(LintError {
                        code: "P11".into(),
                        severity: Severity::Warning,
                        task_ids: vec![t.id.clone()],
                        message: format!(
                            "task `{}` writes `{}` but lacks `{}` lock (auto-added)",
                            t.id, w, lock
                        ),
                    });
                }
            }
        }
    }

    errs
}

/// Apply P11 auto-adds (linter auto-adds matching lock + warning). Returns (fixed plan, warnings).
pub fn auto_fix_p11(plan: &Plan) -> (Plan, Vec<LintError>) {
    let mut plan = plan.clone();
    let mut warns = Vec::new();
    for t in &mut plan.tasks {
        let mut adds = Vec::new();
        for w in &t.files_write {
            let base = w.rsplit('/').next().unwrap_or(w);
            if LOCKFILE_MANIFESTS.iter().any(|m| *m == base || *m == w) {
                let lock = format!("file:{base}");
                if !t.locks.iter().any(|l| l == &lock) {
                    adds.push(lock.clone());
                }
            }
        }
        for l in adds {
            warns.push(LintError {
                code: "P11".into(),
                severity: Severity::Warning,
                task_ids: vec![t.id.clone()],
                message: format!("auto-added `{}` lock", l),
            });
            t.locks.push(l);
        }
    }
    (plan, warns)
}

fn check_argv_allowed(c: &Check, allowed: &[String], t: &TaskCard, errs: &mut Vec<LintError>) {
    if let Check::Command { argv, .. } = c {
        if let Some(prog) = argv.first() {
            if !allowed.is_empty() && !allowed.iter().any(|p| p == prog) {
                errs.push(LintError {
                    code: "P8".into(),
                    severity: Severity::Error,
                    task_ids: vec![t.id.clone()],
                    message: format!("check argv[0] `{prog}` not in checks.allowed_programs"),
                });
            }
        }
    }
}

fn comp_path_prefix(_w: &str) -> &str {
    ""
}

fn shares_lock(a: &TaskCard, b: &TaskCard) -> bool {
    a.locks.iter().any(|l| b.locks.iter().any(|m| m == l))
}

fn dependency_path(from: &TaskCard, to: &TaskCard, tasks: &[TaskCard]) -> bool {
    // is `to` reachable from `from` via depends_on?
    let mut stack: Vec<&str> = from.depends_on.iter().map(|s| s.as_str()).collect();
    let mut seen = std::collections::BTreeSet::new();
    while let Some(cur) = stack.pop() {
        if cur == to.id {
            return true;
        }
        if !seen.insert(cur.to_string()) {
            continue;
        }
        if let Some(t) = tasks.iter().find(|t| t.id == cur) {
            stack.extend(t.depends_on.iter().map(|s| s.as_str()));
        }
    }
    false
}

fn find_cycle(tasks: &[TaskCard]) -> Option<String> {
    let adj = |id: &str| -> Vec<String> {
        tasks
            .iter()
            .find(|t| t.id == id)
            .map(|t| t.depends_on.clone())
            .unwrap_or_default()
    };
    let ids: Vec<String> = tasks.iter().map(|t| t.id.clone()).collect();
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

fn max_chain_depth(tasks: &[TaskCard]) -> u32 {
    fn depth(
        id: &str,
        tasks: &[TaskCard],
        memo: &mut std::collections::BTreeMap<String, u32>,
        seen: &mut std::collections::BTreeSet<String>,
    ) -> u32 {
        if let Some(d) = memo.get(id) {
            return *d;
        }
        if !seen.insert(id.to_string()) {
            return 0;
        }
        let t = tasks.iter().find(|t| t.id == id);
        let d = t
            .map(|t| {
                1 + t
                    .depends_on
                    .iter()
                    .map(|x| depth(x, tasks, memo, seen))
                    .max()
                    .unwrap_or(0)
            })
            .unwrap_or(0);
        seen.remove(id);
        memo.insert(id.to_string(), d);
        d
    }
    let mut memo = std::collections::BTreeMap::new();
    let mut seen = std::collections::BTreeSet::new();
    tasks
        .iter()
        .map(|t| depth(&t.id, tasks, &mut memo, &mut seen))
        .max()
        .unwrap_or(0)
}
