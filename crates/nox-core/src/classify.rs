//! Deterministic failure classifier (NOX spec 2.11.2). Pure. First matching rule wins. Rules = rules/classifier.toml.

use nox_protocol::{CheckPhase, CheckStatus, CheckType, Design, FailureClass, OracleTier};
use regex::Regex;

const RULES_TOML: &str = include_str!("../rules/classifier.toml");

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckKind {
    Command,
    Signature,
    FileExists,
}

/// A check result fed to the classifier.
#[derive(Clone, Debug)]
pub struct CheckResult {
    pub id: String,
    pub tier: OracleTier,
    pub kind: CheckKind,
    pub status: CheckStatus,
    pub output_excerpt: String,
}

/// Classifier input (NOX spec 2.11.2).
#[derive(Clone, Debug, Default)]
pub struct ClassifyInput<'a> {
    pub phase: Option<CheckPhase>,
    pub checks: Vec<CheckResult>,
    /// diff paths (name-status); for BOUNDARY_VIOLATION check use `outside_write_set`
    pub diff_files: Vec<String>,
    pub outside_write_set: Vec<String>,
    pub adapter_edit_apply_failed: bool,
    pub included_files: Vec<String>,
    pub design: Option<&'a Design>,
    /// pre-dispatch token estimate over budget / adapter context exceeded / diff too large w/ fails / attempts
    pub task_too_large: bool,
    pub language: Option<String>,
    /// raw combined output for language matching + excerpt
    pub output: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Classified {
    pub class: FailureClass,
    pub signature_strict: String,
    pub signature_loose: String,
    pub evidence_excerpt: String,
}

#[derive(Clone, Debug, Default)]
struct Rules {
    oom: Vec<String>,
    edit_apply: Vec<String>,
    not_implemented: Vec<String>,
    env: Vec<String>,
    languages: Vec<LanguageRules>,
}

#[derive(Clone, Debug, Default)]
struct LanguageRules {
    name: String,
    aliases: Vec<String>,
    syntax: Vec<String>,
    import: Vec<String>,
    type_: Vec<String>,
    test_assert: Vec<String>,
}

fn load_rules() -> Rules {
    let v: toml::Value =
        toml::from_str(RULES_TOML).unwrap_or(toml::Value::Table(Default::default()));
    let arr = |k: &str| -> Vec<String> {
        v.get(k)
            .and_then(|x| x.get("patterns").or_else(|| x.get("markers")))
            .and_then(|a| a.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|s| s.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default()
    };
    let oom = arr("oom");
    let edit_apply = arr("edit_apply");
    let not_implemented = v
        .get("not_implemented")
        .and_then(|x| x.get("markers"))
        .and_then(|a| a.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|s| s.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let env = arr("env");
    let languages = v
        .get("language")
        .and_then(|l| l.as_array())
        .map(|langs| {
            langs
                .iter()
                .map(|l| {
                    let get = |k: &str| {
                        l.get(k)
                            .and_then(|a| a.as_array())
                            .map(|a| {
                                a.iter()
                                    .filter_map(|s| s.as_str().map(String::from))
                                    .collect()
                            })
                            .unwrap_or_default()
                    };
                    LanguageRules {
                        name: l
                            .get("name")
                            .and_then(|s| s.as_str())
                            .unwrap_or("")
                            .to_string(),
                        aliases: get("aliases"),
                        syntax: get("syntax"),
                        import: get("import"),
                        type_: get("type"),
                        test_assert: get("test_assert"),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    Rules {
        oom,
        edit_apply,
        not_implemented,
        env,
        languages,
    }
}

fn any_match(patterns: &[String], hay: &str) -> bool {
    patterns.iter().any(|p| {
        regex::Regex::new(p)
            .map(|r| r.is_match(hay))
            .unwrap_or_else(|_| hay.contains(p))
    })
}

/// classify (NOX spec 2.11.2 ordered rules).
pub fn classify(input: &ClassifyInput) -> Classified {
    let rules = load_rules();
    let combined = {
        let mut s = input.output.clone();
        for c in &input.checks {
            s.push('\n');
            s.push_str(&c.output_excerpt);
        }
        s
    };
    let combined_lc = combined.clone(); // case-sensitive patterns per spec; keep original

    // gather output for class detection
    let output_for_class = combined_lc.clone();

    let class = classify_class(input, &rules, &output_for_class);

    // language-appropriate first-line pattern for excerpt
    let first_pattern = first_line_pattern_for(&rules, class, input.language.as_deref());
    let (strict_excerpt, loose_excerpt) = crate::normalize::excerpt(&combined, &first_pattern);
    let cname = class_name(class);
    let signature_strict = crate::normalize::signature_strict(cname, &strict_excerpt);
    let signature_loose = crate::normalize::signature_loose(cname, &loose_excerpt);

    Classified {
        class,
        signature_strict,
        signature_loose,
        evidence_excerpt: strict_excerpt,
    }
}

fn classify_class(input: &ClassifyInput, rules: &Rules, output: &str) -> FailureClass {
    // 1. any check timeout
    if input
        .checks
        .iter()
        .any(|c| c.status == CheckStatus::Timeout)
    {
        return FailureClass::Timeout;
    }
    // 2. any check error (program missing / spawn failure)
    if input.checks.iter().any(|c| c.status == CheckStatus::Error) {
        return FailureClass::Env;
    }
    // 3. OOM patterns
    if any_match(&rules.oom, output) {
        return FailureClass::Oom;
    }
    // 4. diff touches paths outside files_write
    if !input.outside_write_set.is_empty() {
        return FailureClass::BoundaryViolation;
    }
    // 5. adapter/edit layer reported edit-apply failure
    if input.adapter_edit_apply_failed || any_match(&rules.edit_apply, output) {
        return FailureClass::EditApplyFailed;
    }
    // 6. phase in {post_rebase, integration, checkpoint} and a check failed
    let integration_phase = matches!(
        input.phase,
        Some(CheckPhase::PostRebase) | Some(CheckPhase::Integration) | Some(CheckPhase::Checkpoint)
    );
    let any_failed = input.checks.iter().any(|c| {
        matches!(
            c.status,
            CheckStatus::Fail | CheckStatus::Error | CheckStatus::Timeout
        )
    });
    if integration_phase && any_failed {
        return FailureClass::IntegrationFailure;
    }
    // 7. tier-O3 (signature) check failed
    if input.checks.iter().any(|c| {
        c.kind == CheckKind::Signature && c.tier == OracleTier::O3 && c.status == CheckStatus::Fail
    }) {
        return FailureClass::ContractMismatch;
    }
    // 8. language patterns SYNTAX -> IMPORT -> TYPE -> TEST_ASSERT
    if let Some(lang) = select_language(rules, input.language.as_deref(), output, input.design) {
        if any_match(&lang.syntax, output) {
            return FailureClass::Syntax;
        }
        // IMPORT
        if any_match(&lang.import, output) {
            return import_classification(output, rules, input);
        }
        if any_match(&lang.type_, output) {
            return FailureClass::Type;
        }
        if any_match(&lang.test_assert, output) {
            return FailureClass::TestAssert;
        }
    }
    // 9. ENV patterns
    if any_match(&rules.env, output) {
        return FailureClass::Env;
    }
    // 10. TASK_TOO_LARGE heuristics
    if input.task_too_large {
        return FailureClass::TaskTooLarge;
    }
    // 11. UNKNOWN
    FailureClass::Unknown
}

/// IMPORT classification detail (NOX spec 2.11.2).
fn import_classification(output: &str, _rules: &Rules, input: &ClassifyInput) -> FailureClass {
    let missing = extract_missing_module(output);
    // names a package in design.tech.libraries -> ENV (install needed)
    if let Some(d) = input.design {
        if let Some(m) = &missing {
            // missing module/symbol path matches a file in design.layout or a project path -> CONTEXT_MISSING
            if d.layout.iter().any(|p| path_matches_missing(p, m))
                || input
                    .included_files
                    .iter()
                    .any(|p| path_matches_missing(p, m))
            {
                return FailureClass::ContextMissing;
            }
            if d.tech.libraries.iter().any(|lib| {
                lib == m
                    || m.starts_with(&format!("{lib}."))
                    || m.starts_with(&format!("{lib}/"))
                    || m == lib.as_str()
            }) {
                return FailureClass::Env;
            }
        }
    }
    // also: project file referenced -> CONTEXT_MISSING (Rust cannot find module etc.)
    if let Some(m) = &missing {
        if input
            .included_files
            .iter()
            .any(|p| path_matches_missing(p, m))
        {
            return FailureClass::ContextMissing;
        }
    }
    FailureClass::ImportMissing
}

fn path_matches_missing(project_path: &str, missing: &str) -> bool {
    let p = project_path.replace('\\', "/");
    let m = missing
        .replace('\\', "/")
        .trim_matches(['<', '>', '"', '\''])
        .to_string();
    if m.is_empty() {
        return false;
    }
    let pnorm = p.trim_start_matches("./");
    // module name vs file: `auth.hash` ~ `auth/hash.py`; `crate::x` ~ `x.rs`; `a.b.C` ~ `a/b/C.java`
    let m_dots = m
        .replace("::", ".")
        .replace('/', ".")
        .trim_end_matches(".py")
        .trim_end_matches(".rs")
        .trim_end_matches(".java")
        .trim_end_matches(".js")
        .trim_end_matches(".ts")
        .trim_end_matches(".h")
        .trim_end_matches(".hpp")
        .trim_end_matches(".c")
        .trim_end_matches(".cpp")
        .to_string();
    let p_stem = pnorm
        .rsplit('/')
        .next()
        .unwrap_or(pnorm)
        .split('.')
        .next()
        .unwrap_or("")
        .to_string();
    let p_dots = pnorm
        .trim_end_matches(".py")
        .trim_end_matches(".rs")
        .trim_end_matches(".java")
        .replace('/', ".");
    pnorm.ends_with(&m)
        || m.ends_with(&pnorm)
        || p_dots == m_dots
        || p_stem == m_dots.rsplit('.').next().unwrap_or(&m_dots)
        || pnorm.contains(&m.replace('.', "/"))
}

fn extract_missing_module(output: &str) -> Option<String> {
    // Python `ModuleNotFoundError: No module named 'x'`; `ImportError: cannot import name 'x' from 'y'`
    for pat in [
        r#"No module named ['\"]([^'\"]+)['\"]"#,
        r#"cannot import name ['\"]([^'\"]+)['\"]"#,
        r"unresolved import [`']([^`'\s]+)",
        r"cannot find (?:module|package|crate) [`']([^`'\s]+)",
        r#"Cannot find module ['\"]([^'\"]+)['\"]"#,
        r"package (\S+) does not exist",
        r"fatal error: ([^:\n]+): No such file",
    ] {
        if let Ok(rx) = Regex::new(pat) {
            if let Some(c) = rx.captures(output) {
                return c.get(1).map(|m| m.as_str().to_string());
            }
        }
    }
    None
}

fn select_language<'a>(
    rules: &'a Rules,
    lang: Option<&str>,
    output: &str,
    design: Option<&Design>,
) -> Option<&'a LanguageRules> {
    let want = lang
        .map(|s| s.to_lowercase())
        .or_else(|| design.map(|d| format!("{:?}", d.tech.language).to_lowercase()));
    // explicit language
    if let Some(w) = &want {
        if let Some(l) = rules
            .languages
            .iter()
            .find(|l| &l.name == w || l.aliases.iter().any(|a| a == w))
        {
            return Some(l);
        }
        // normalize "typescript"->"javascript","cpp"->"c"
        if w == "typescript" || w == "ts" {
            return rules.languages.iter().find(|l| l.name == "javascript");
        }
        if w == "cpp" || w == "c++" || w == "cxx" {
            return rules.languages.iter().find(|l| l.name == "c");
        }
    }
    // else scan: prefer language whose patterns match output
    rules.languages.iter().find(|l| {
        any_match(&l.syntax, output)
            || any_match(&l.import, output)
            || any_match(&l.type_, output)
            || any_match(&l.test_assert, output)
    })
}

fn first_line_pattern_for(rules: &Rules, class: FailureClass, lang: Option<&str>) -> String {
    let l = select_language(rules, lang, "", None);
    let pats: Vec<String> = match class {
        FailureClass::Syntax => l.map(|x| x.syntax.clone()).unwrap_or_default(),
        FailureClass::ImportMissing | FailureClass::ContextMissing => {
            l.map(|x| x.import.clone()).unwrap_or_default()
        }
        FailureClass::Type | FailureClass::ContractMismatch => {
            l.map(|x| x.type_.clone()).unwrap_or_default()
        }
        FailureClass::TestAssert => l.map(|x| x.test_assert.clone()).unwrap_or_default(),
        _ => vec![],
    };
    pats.first().cloned().unwrap_or_default()
}

pub fn class_name(c: FailureClass) -> &'static str {
    match c {
        FailureClass::Syntax => "SYNTAX",
        FailureClass::Type => "TYPE",
        FailureClass::TestAssert => "TEST_ASSERT",
        FailureClass::ImportMissing => "IMPORT_MISSING",
        FailureClass::EditApplyFailed => "EDIT_APPLY_FAILED",
        FailureClass::ContractMismatch => "CONTRACT_MISMATCH",
        FailureClass::ContextMissing => "CONTEXT_MISSING",
        FailureClass::TaskTooLarge => "TASK_TOO_LARGE",
        FailureClass::BoundaryViolation => "BOUNDARY_VIOLATION",
        FailureClass::IntegrationFailure => "INTEGRATION_FAILURE",
        FailureClass::Env => "ENV",
        FailureClass::Timeout => "TIMEOUT",
        FailureClass::Oom => "OOM",
        FailureClass::Infra => "INFRA",
        FailureClass::Flaky => "FLAKY",
        FailureClass::Unknown => "UNKNOWN",
    }
}

/// The output shows an out-of-memory failure (the classifier's OOM rule).
pub fn is_oom(output: &str) -> bool {
    any_match(&load_rules().oom, output)
}

pub fn not_implemented_markers() -> Vec<String> {
    load_rules().not_implemented
}

/// helper for callers building CheckResult from nox-protocol::CheckType.
pub fn check_kind(t: CheckType) -> CheckKind {
    match t {
        CheckType::Command => CheckKind::Command,
        CheckType::Signature => CheckKind::Signature,
        CheckType::FileExists => CheckKind::FileExists,
    }
}
