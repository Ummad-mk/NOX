//! `nox-intel::planner`: `Planner` trait + `ManualPaste` provider, prompt rendering, reply extractor,
//! schema validation, design/plan reply parsing and repair prompts. (NOX spec Phase 3 + 2.3.4.)
//! Prompt templates are embedded with `include_str!`; they are NOT the verbatim spec Appendix A (see OPEN_QUESTIONS).

use nox_core::design::{self, LintError, Severity};
use nox_core::plan::{self, LintConfig};
use nox_protocol::{Design, Plan, PlannerKind};
use serde::{Deserialize, Serialize};

pub const DESIGN_TEMPLATE: &str = include_str!("../../../prompts/planner_design_v1.md");
pub const DECOMPOSE_TEMPLATE: &str = include_str!("../../../prompts/planner_decompose_v1.md");
pub const SPLIT_TEMPLATE: &str = include_str!("../../../prompts/planner_split_v1.md");
pub const REPLAN_TEMPLATE: &str = include_str!("../../../prompts/planner_replan_v1.md");
pub const DESIGN_TEMPLATE_VERSION: &str = "planner_design_v1";
pub const DECOMPOSE_TEMPLATE_VERSION: &str = "planner_decompose_v1";
pub const SPLIT_TEMPLATE_VERSION: &str = "planner_split_v1";
pub const REPLAN_TEMPLATE_VERSION: &str = "planner_replan_v1";

/// A pending planner request. `prompt` is written to `.nox/prompts/<request_id>.md`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PendingRequest {
    pub request_id: String,
    pub kind: PlannerKind,
    pub prompt: String,
    pub prompt_template_version: String,
}

/// Planner provider (NOX spec Phase 3). `ManualPaste` now; API/local providers in Phase 6.
pub trait Planner {
    fn request(&mut self, request_id: &str, kind: PlannerKind, prompt: &str) -> PendingRequest;
}

/// No model API: the prompt is written to a file, the user pastes it into any AI chat and
/// feeds the reply back with `nox plan --reply <file>`.
#[derive(Default)]
pub struct ManualPaste;

impl Planner for ManualPaste {
    fn request(&mut self, request_id: &str, kind: PlannerKind, prompt: &str) -> PendingRequest {
        PendingRequest {
            request_id: request_id.to_string(),
            kind,
            prompt: prompt.to_string(),
            prompt_template_version: template_version(kind).to_string(),
        }
    }
}

/// Exact instruction printed for manual paste (NOX spec Phase 3 req1).
pub const MANUAL_PASTE_INSTRUCTION: &str =
    "Paste this file's content into your AI chat, then run: `nox plan --reply <file>`";

pub fn template_version(kind: PlannerKind) -> &'static str {
    match kind {
        PlannerKind::Design => DESIGN_TEMPLATE_VERSION,
        PlannerKind::Decompose => DECOMPOSE_TEMPLATE_VERSION,
        PlannerKind::Replan => REPLAN_TEMPLATE_VERSION,
        PlannerKind::Split => SPLIT_TEMPLATE_VERSION,
        PlannerKind::Critique => "planner_critique_v1",
        PlannerKind::Diagnose => "planner_diagnose_v1",
        PlannerKind::TestsRepair => "planner_tests_repair_v1",
    }
}

// ---------------------------------------------------------------- project state

const MAX_TREE_DEPTH: usize = 3;
const MAX_TREE_ENTRIES: usize = 200;
const MAX_README_CHARS: usize = 2000;

/// `<project_state>` block contents (NOX spec Phase 3 req1).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectState {
    pub goal: String,
    /// depth ≤ 3, ≤ 200 entries; deeper paths collapse to their depth-3 directory (`dir/`)
    pub tree: Vec<String>,
    pub tree_truncated: bool,
    pub languages: Vec<String>,
    pub manifests: Vec<String>,
    pub readme: Option<String>,
}

impl ProjectState {
    /// Build from the project's tracked file list (e.g. `git ls-files`) and README text, if any.
    pub fn from_files(goal: &str, files: &[String], readme: Option<&str>) -> ProjectState {
        let mut tree = std::collections::BTreeSet::new();
        let mut languages = std::collections::BTreeSet::new();
        let mut manifests = std::collections::BTreeSet::new();
        for f in files {
            let f = f.replace('\\', "/");
            let parts: Vec<&str> = f.split('/').filter(|p| !p.is_empty()).collect();
            if parts.is_empty() || parts[0] == ".nox" {
                continue;
            }
            let entry = if parts.len() > MAX_TREE_DEPTH {
                format!("{}/", parts[..MAX_TREE_DEPTH].join("/"))
            } else {
                parts.join("/")
            };
            tree.insert(entry);
            let base = *parts.last().unwrap();
            if let Some(lang) = language_of(base) {
                languages.insert(lang.to_string());
            }
            if plan::LOCKFILE_MANIFESTS.contains(&base) {
                manifests.insert(f.clone());
            }
        }
        let tree_truncated = tree.len() > MAX_TREE_ENTRIES;
        ProjectState {
            goal: goal.to_string(),
            tree: tree.into_iter().take(MAX_TREE_ENTRIES).collect(),
            tree_truncated,
            languages: languages.into_iter().collect(),
            manifests: manifests.into_iter().collect(),
            readme: readme.map(|r| r.chars().take(MAX_README_CHARS).collect()),
        }
    }

    pub fn render(&self) -> String {
        let mut s = String::from("<project_state>\n");
        s.push_str(&format!("goal: {}\n", self.goal));
        s.push_str(&format!("languages: {}\n", list_or_none(&self.languages)));
        s.push_str(&format!("manifests: {}\n", list_or_none(&self.manifests)));
        s.push_str("files:\n");
        for t in &self.tree {
            s.push_str(&format!("  {t}\n"));
        }
        if self.tree_truncated {
            s.push_str(&format!("  … (truncated at {MAX_TREE_ENTRIES} entries)\n"));
        }
        match &self.readme {
            Some(r) => s.push_str(&format!("readme:\n<data>\n{r}\n</data>\n")),
            None => s.push_str("readme: none\n"),
        }
        s.push_str("</project_state>\n");
        s
    }
}

fn list_or_none(v: &[String]) -> String {
    if v.is_empty() {
        "none".into()
    } else {
        v.join(", ")
    }
}

fn language_of(file_name: &str) -> Option<&'static str> {
    let ext = file_name.rsplit_once('.').map(|(_, e)| e)?;
    Some(match ext {
        "py" => "python",
        "rs" => "rust",
        "ts" | "tsx" => "typescript",
        "js" | "jsx" | "mjs" | "cjs" => "javascript",
        "java" => "java",
        "c" | "h" => "c",
        "cc" | "cpp" | "cxx" | "hpp" | "hh" => "cpp",
        "go" => "go",
        _ => return None,
    })
}

// ---------------------------------------------------------------- prompts

fn schema_block(schema: &serde_json::Value) -> String {
    format!(
        "JSON Schema for the reply:\n```json\n{}\n```\n",
        serde_json::to_string_pretty(schema).expect("schema serializes")
    )
}

/// Design prompt = template + `<project_state>` + schema (+ rejection notes from `nox reject --note`).
pub fn render_design_prompt(state: &ProjectState, rejection_notes: &[String]) -> String {
    let mut s = String::from(DESIGN_TEMPLATE);
    s.push('\n');
    s.push_str(&state.render());
    if !rejection_notes.is_empty() {
        s.push_str("\nThe user rejected the previous design. Address these notes:\n<data>\n");
        for n in rejection_notes {
            s.push_str(&format!("- {n}\n"));
        }
        s.push_str("</data>\n");
    }
    s.push('\n');
    s.push_str(&schema_block(&nox_protocol::design_schema()));
    s
}

/// Limits passed to the decompose request.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct DecomposeLimits {
    pub max_tasks: u32,
    pub max_dependency_depth: u32,
    pub allowed_programs_count: usize,
}

/// Decompose prompt = template + approved design (full JSON) + limits + allowed programs
/// + the agent catalog (when there is one) + schema.
pub fn render_decompose_prompt(
    design: &Design,
    limits: &DecomposeLimits,
    allowed_programs: &[String],
    agents: Option<&str>,
) -> String {
    let mut s = String::from(DECOMPOSE_TEMPLATE);
    s.push_str("\n<design>\n```json\n");
    s.push_str(&serde_json::to_string_pretty(design).expect("design serializes"));
    s.push_str("\n```\n</design>\n\n<limits>\n");
    s.push_str(&format!(
        "max_tasks: {}\nmax_dependency_depth: {}\nallowed_programs: {}\n",
        limits.max_tasks,
        limits.max_dependency_depth,
        allowed_programs.join(", ")
    ));
    s.push_str("</limits>\n\n");
    if let Some(a) = agents {
        s.push_str(a.trim_end());
        s.push_str("\n\n");
    }
    s.push_str(&schema_block(&nox_protocol::plan_schema()));
    s
}

/// Prompt asking the planner to split `parent` (ladder R4). `failure` is what the last attempts
/// ended with; `contracts` are the design's contracts for the parent's files.
pub fn render_split_prompt(
    parent: &nox_protocol::TaskCard,
    failure: &str,
    conventions: Option<&serde_json::Value>,
    contracts: &[nox_protocol::Contract],
    limits: &nox_core::split::SplitLimits,
    allowed_programs: &[String],
) -> String {
    let mut s = String::from(SPLIT_TEMPLATE);
    s.push_str("\n<task>\n```json\n");
    s.push_str(&serde_json::to_string_pretty(parent).expect("card serializes"));
    s.push_str("\n```\n</task>\n\n");
    if !contracts.is_empty() {
        s.push_str("<contracts>\n```json\n");
        s.push_str(&serde_json::to_string_pretty(contracts).expect("contracts serialize"));
        s.push_str("\n```\n</contracts>\n\n");
    }
    if let Some(c) = conventions {
        s.push_str("<conventions>\n```json\n");
        s.push_str(&serde_json::to_string_pretty(c).expect("conventions serialize"));
        s.push_str("\n```\n</conventions>\n\n");
    }
    s.push_str("<failure>\n<data>\n");
    s.push_str(failure.trim());
    s.push_str("\n</data>\n</failure>\n\n<limits>\n");
    s.push_str(&format!(
        "children: {} to {}\nmax_split_depth: {}\nallowed_programs: {}\n</limits>\n\n",
        limits.min_children,
        limits.max_children,
        limits.max_depth,
        allowed_programs.join(", ")
    ));
    s.push_str(&schema_block(&nox_protocol::split_schema()));
    s
}

/// Pretty JSON of anything serializable, so the prompt builders can take values of any type.
trait Pretty {
    fn pretty(&self) -> String;
}

impl<T: serde::Serialize + ?Sized> Pretty for T {
    fn pretty(&self) -> String {
        serde_json::to_string_pretty(self).expect("serializes")
    }
}

/// Prompt asking the planner to replan the run (ladder R6). `report` says what failed; `finished`
/// is a compact list of the frozen tasks; `replace` are the full cards of what is replaced.
/// `first_id` is the number the new ids start at (`T<first_id>`).
#[allow(clippy::too_many_arguments)]
pub fn render_replan_prompt(
    report: &serde_json::Value,
    finished: &serde_json::Value,
    replace: &[nox_protocol::TaskCard],
    conventions: Option<&serde_json::Value>,
    contracts: &[nox_protocol::Contract],
    first_id: u64,
    max_tasks: u32,
    allowed_programs: &[String],
) -> String {
    let json = |v: &dyn Pretty| v.pretty();
    let mut s = String::from(REPLAN_TEMPLATE);
    s.push_str("\n<failure_report>\n<data>\n```json\n");
    s.push_str(&json(report));
    s.push_str("\n```\n</data>\n</failure_report>\n\n<finished>\n```json\n");
    s.push_str(&json(finished));
    s.push_str("\n```\n</finished>\n\n<replace>\n```json\n");
    s.push_str(&json(&replace));
    s.push_str("\n```\n</replace>\n\n");
    if !contracts.is_empty() {
        s.push_str("<contracts>\n```json\n");
        s.push_str(&json(&contracts));
        s.push_str("\n```\n</contracts>\n\n");
    }
    if let Some(c) = conventions {
        s.push_str("<conventions>\n```json\n");
        s.push_str(&json(c));
        s.push_str("\n```\n</conventions>\n\n");
    }
    s.push_str(&format!(
        "<limits>\nfirst new id: T{first_id}\nmax_tasks: {max_tasks}\nallowed_programs: {}\n</limits>\n\n",
        allowed_programs.join(", ")
    ));
    s.push_str(&schema_block(&nox_protocol::replan_schema()));
    s
}

// ---------------------------------------------------------------- extraction

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoJsonFound;
pub const NO_JSON_FOUND: &str = "NO_JSON_FOUND";
pub const REPAIR_NO_JSON: &str = "Return ONLY the JSON object in one ```json code block.";

/// **Reply extraction (exact algorithm, NOX spec Phase 3 req2):**
/// (a) read reply; (b) find all fenced code blocks; (c) pick the FIRST block whose info string is `json`
/// or empty and whose content parses as a JSON object; (d) if none, try parsing the whole text as JSON;
/// (e) if still none → `NO_JSON_FOUND` (repair prompt [`REPAIR_NO_JSON`]). (f) storing the raw reply is
/// the caller's job. Blocks nested inside other fences are searched after all top-level blocks.
pub fn extract_json(reply: &str) -> Result<serde_json::Value, NoJsonFound> {
    // Windows editors and PowerShell 5.1 save UTF-8 with a BOM; it would hide the first fence
    let reply = reply.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let mut pending = vec![reply.clone()];
    while !pending.is_empty() {
        let mut nested = Vec::new();
        for text in &pending {
            for (info, content) in find_fenced_blocks(text) {
                let info_l = info.trim().to_ascii_lowercase();
                if info_l.is_empty() || info_l == "json" {
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(content.trim()) {
                        if v.is_object() {
                            return Ok(v);
                        }
                    }
                }
                nested.push(content);
            }
        }
        pending = nested;
    }
    match serde_json::from_str::<serde_json::Value>(reply.trim()) {
        Ok(v) if v.is_object() => Ok(v),
        _ => Err(NoJsonFound),
    }
}

/// Find all top-level fenced code blocks. A fence of N backticks closes only on ≥ N backticks,
/// so a longer outer fence can contain inner fences. Returns `(info, content)`.
pub fn find_fenced_blocks(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let trimmed = lines[i].trim_start();
        if let Some(fence_len) = fence_len(trimmed) {
            let info = trimmed[fence_len..].trim().to_string();
            let mut content = String::new();
            let mut j = i + 1;
            let mut closed = false;
            while j < lines.len() {
                let l = lines[j];
                if is_fence_close(l.trim(), fence_len) {
                    closed = true;
                    break;
                }
                content.push_str(l);
                content.push('\n');
                j += 1;
            }
            if content.ends_with('\n') {
                content.pop();
            }
            out.push((info, content));
            i = if closed { j + 1 } else { j };
        } else {
            i += 1;
        }
    }
    out
}

fn fence_len(trimmed: &str) -> Option<usize> {
    let n = trimmed.chars().take_while(|c| *c == '`').count();
    if n >= 3 {
        Some(n)
    } else {
        None
    }
}

fn is_fence_close(trimmed: &str, fence_len: usize) -> bool {
    let n = trimmed.chars().take_while(|c| *c == '`').count();
    n >= fence_len && trimmed.chars().all(|c| c == '`')
}

// ---------------------------------------------------------------- validation

/// One validation error (`code`, JSON `path`, `message`) — the shape used in repair prompts and events.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LintMsg {
    pub code: String,
    pub path: String,
    pub message: String,
}

impl LintMsg {
    pub fn new(code: &str, path: &str, message: impl Into<String>) -> LintMsg {
        LintMsg {
            code: code.into(),
            path: path.into(),
            message: message.into(),
        }
    }

    fn from_lint(e: &LintError) -> LintMsg {
        LintMsg::new(&e.code, &e.task_ids.join(","), e.message.clone())
    }
}

/// JSON Schema validation; one `SCHEMA` error per violation, with the instance path.
pub fn validate_schema(schema: &serde_json::Value, instance: &serde_json::Value) -> Vec<LintMsg> {
    let validator = match jsonschema::validator_for(schema) {
        Ok(v) => v,
        Err(e) => return vec![LintMsg::new("SCHEMA", "", format!("invalid schema: {e}"))],
    };
    validator
        .iter_errors(instance)
        .map(|e| LintMsg::new("SCHEMA", &e.instance_path().to_string(), e.to_string()))
        .collect()
}

/// Outcome of parsing a planner reply.
#[derive(Clone, Debug)]
pub enum Parsed<T> {
    Valid {
        value: T,
        json: serde_json::Value,
        warnings: Vec<LintMsg>,
    },
    Invalid {
        /// the extracted JSON, when there was one (shown back in the repair prompt)
        json: Option<serde_json::Value>,
        errors: Vec<LintMsg>,
    },
}

fn extract_and_type<T: serde::de::DeserializeOwned>(
    reply: &str,
    schema: &serde_json::Value,
) -> Result<(T, serde_json::Value), (Option<serde_json::Value>, Vec<LintMsg>)> {
    let json = extract_json(reply)
        .map_err(|_| (None, vec![LintMsg::new(NO_JSON_FOUND, "", REPAIR_NO_JSON)]))?;
    let errors = validate_schema(schema, &json);
    if !errors.is_empty() {
        return Err((Some(json), errors));
    }
    match serde_json::from_value::<T>(json.clone()) {
        Ok(v) => Ok((v, json)),
        Err(e) => Err((Some(json), vec![LintMsg::new("SCHEMA", "", e.to_string())])),
    }
}

fn split_severity(errs: &[LintError]) -> (Vec<LintMsg>, Vec<LintMsg>) {
    let errors = errs
        .iter()
        .filter(|e| e.severity == Severity::Error)
        .map(LintMsg::from_lint)
        .collect();
    let warnings = errs
        .iter()
        .filter(|e| e.severity == Severity::Warning)
        .map(LintMsg::from_lint)
        .collect();
    (errors, warnings)
}

/// Extract → schema → typed `Design` → `design::validate` (D1–D11).
pub fn parse_design_reply(reply: &str, allowed_programs: &[String]) -> Parsed<Design> {
    match extract_and_type::<Design>(reply, &nox_protocol::design_schema()) {
        Err((json, errors)) => Parsed::Invalid { json, errors },
        Ok((d, json)) => {
            let (errors, warnings) = split_severity(&design::validate(&d, allowed_programs));
            if errors.is_empty() {
                Parsed::Valid {
                    value: d,
                    json,
                    warnings,
                }
            } else {
                Parsed::Invalid {
                    json: Some(json),
                    errors,
                }
            }
        }
    }
}

/// Extract → schema → typed `Plan` → P11 auto-fix → `plan::lint` (P1–P11). Warnings do not reject.
pub fn parse_plan_reply(
    reply: &str,
    design: &Design,
    cfg: &LintConfig,
    allowed_programs: &[String],
) -> Parsed<Plan> {
    match extract_and_type::<Plan>(reply, &nox_protocol::plan_schema()) {
        Err((json, errors)) => Parsed::Invalid { json, errors },
        Ok((p, _)) => {
            let (p, fixes) = plan::auto_fix_p11(&p);
            let mut lint = plan::lint(&p, design, cfg, allowed_programs);
            lint.extend(fixes);
            let (errors, warnings) = split_severity(&lint);
            let json = serde_json::to_value(&p).expect("plan serializes");
            if errors.is_empty() {
                Parsed::Valid {
                    value: p,
                    json,
                    warnings,
                }
            } else {
                Parsed::Invalid {
                    json: Some(json),
                    errors,
                }
            }
        }
    }
}

/// Extract → schema → typed `SplitReply` → complete the cards from `parent` → split rules (S1–S6)
/// → P11 auto-fix → `plan::lint` (P1–P11) on `plan` with `parent` replaced by the children.
/// The value is the finished children, ready to become tasks.
pub fn parse_split_reply(
    reply: &str,
    parent: &nox_protocol::TaskCard,
    plan: &nox_protocol::Plan,
    design: &Design,
    cfg: &LintConfig,
    allowed_programs: &[String],
    limits: &nox_core::split::SplitLimits,
) -> Parsed<Vec<nox_protocol::TaskCard>> {
    use nox_core::split;
    let invalid =
        |json: Option<serde_json::Value>, errors: Vec<LintMsg>| Parsed::Invalid { json, errors };
    let (typed, _) =
        match extract_and_type::<nox_protocol::SplitReply>(reply, &nox_protocol::split_schema()) {
            Ok(x) => x,
            Err((json, errors)) => return invalid(json, errors),
        };
    let children = split::complete(parent, typed.children);
    let shown = serde_json::json!({ "children": children });
    let rule_errors = split::check(parent, &children, limits);
    if !rule_errors.is_empty() {
        let errors = rule_errors.iter().map(LintMsg::from_lint).collect();
        return invalid(Some(shown), errors);
    }
    let (patched, fixes) = plan::auto_fix_p11(&split::patched(plan, &parent.id, &children));
    let mut lint = plan::lint(&patched, design, cfg, allowed_programs);
    lint.extend(fixes);
    let (errors, warnings) = split_severity(&lint);
    if !errors.is_empty() {
        return invalid(Some(shown), errors);
    }
    let done: Vec<nox_protocol::TaskCard> = children
        .iter()
        .filter_map(|c| patched.tasks.iter().find(|t| t.id == c.id).cloned())
        .collect();
    Parsed::Valid {
        json: serde_json::json!({ "children": done }),
        value: done,
        warnings,
    }
}

/// Extract → schema → typed `ReplanReply` → refuse contract changes → replan rules (R1–R4) → P11
/// auto-fix → `plan::lint` (P1–P11) on the plan the replan leaves: the frozen tasks plus the new
/// ones. `existing` is every task id the run ever had, `frozen` the done ones.
pub fn parse_replan_reply(
    reply: &str,
    current: &nox_protocol::Plan,
    frozen: &std::collections::BTreeSet<String>,
    existing: &std::collections::BTreeSet<String>,
    design: &Design,
    cfg: &LintConfig,
    allowed_programs: &[String],
) -> Parsed<nox_protocol::ReplanReply> {
    use nox_core::replan;
    let invalid =
        |json: Option<serde_json::Value>, errors: Vec<LintMsg>| Parsed::Invalid { json, errors };
    let (typed, json) = match extract_and_type::<nox_protocol::ReplanReply>(
        reply,
        &nox_protocol::replan_schema(),
    ) {
        Ok(x) => x,
        Err((json, errors)) => return invalid(json, errors),
    };
    // contracts and conventions are fixed in this part: a reply that carries them is refused
    if ["contracts", "conventions", "design"]
        .iter()
        .any(|k| json.get(k).is_some())
    {
        return invalid(
            Some(json),
            vec![LintMsg::new(
                "R5",
                "",
                "contract and convention changes are not supported yet: leave `contracts`, `conventions` and `design` out and keep to the design as it is",
            )],
        );
    }
    let rule_errors = replan::check(&typed, existing, frozen);
    if !rule_errors.is_empty() {
        let errors = rule_errors.iter().map(LintMsg::from_lint).collect();
        return invalid(Some(json), errors);
    }
    let (merged, fixes) = plan::auto_fix_p11(&replan::merged(current, frozen, &typed));
    let mut lint = plan::lint(&merged, design, cfg, allowed_programs);
    lint.extend(fixes);
    let (errors, warnings) = split_severity(&lint);
    if !errors.is_empty() {
        return invalid(Some(json), errors);
    }
    let tasks: Vec<nox_protocol::TaskCard> = typed
        .tasks
        .iter()
        .filter_map(|t| merged.tasks.iter().find(|m| m.id == t.id).cloned())
        .collect();
    let value = nox_protocol::ReplanReply {
        tasks,
        groups: typed.groups,
    };
    Parsed::Valid {
        json: serde_json::to_value(&value).expect("reply serializes"),
        value,
        warnings,
    }
}

/// Repair prompt (`.nox/prompts/<request_id>-repair<n>.md`): previous JSON, the error list
/// (code, path, message) and "Return the full corrected JSON in one ```json block".
pub fn repair_prompt(
    request_id: &str,
    previous_json: Option<&serde_json::Value>,
    errors: &[LintMsg],
    n: u32,
) -> String {
    let mut s = format!("# NOX repair request {request_id}, round {n}\n\n");
    s.push_str("Your previous reply was rejected.\n\n");
    match previous_json {
        Some(j) => {
            s.push_str("Previous JSON:\n```json\n");
            s.push_str(&serde_json::to_string_pretty(j).expect("json serializes"));
            s.push_str("\n```\n\n");
        }
        None => s.push_str("Previous reply contained no JSON object.\n\n"),
    }
    s.push_str("Errors:\n");
    for e in errors {
        s.push_str(&format!(
            "- code={} path={} message={}\n",
            e.code,
            if e.path.is_empty() { "-" } else { &e.path },
            e.message
        ));
    }
    s.push_str("\nReturn the full corrected JSON in one ```json block.\n");
    s
}

/// `.nox/prompts/<request_id>.md`.
pub fn prompt_path(project_root: &std::path::Path, request_id: &str) -> std::path::PathBuf {
    project_root
        .join(".nox")
        .join("prompts")
        .join(format!("{request_id}.md"))
}

/// `.nox/prompts/<request_id>-repair<n>.md`.
pub fn repair_path(project_root: &std::path::Path, request_id: &str, n: u32) -> std::path::PathBuf {
    project_root
        .join(".nox")
        .join("prompts")
        .join(format!("{request_id}-repair{n}.md"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(reply: &str) -> i64 {
        extract_json(reply).unwrap()["a"].as_i64().unwrap()
    }

    #[test]
    fn extraction_reply_shapes() {
        // 1 JSON in a block
        assert_eq!(a("here:\n```json\n{\"a\":1}\n```"), 1);
        // 2 JSON without fence
        assert_eq!(a("{\"a\":2}"), 2);
        // 3 prose + block + prose
        assert_eq!(a("blah\n```json\n{\"a\":3}\n```\nmore"), 3);
        // 4 two blocks, first valid
        assert_eq!(a("```json\n{\"a\":4}\n```\n```json\n{\"a\":9}\n```"), 4);
        // 5 two blocks, first invalid JSON → first *parsable object*
        assert_eq!(a("```json\n{oops}\n```\n```json\n{\"a\":5}\n```"), 5);
        // 6 block labelled JSON (case-insensitive)
        assert_eq!(a("```JSON\n{\"a\":6}\n```"), 6);
        // 7 empty info string
        assert_eq!(a("```\n{\"a\":7}\n```"), 7);
        // 8 nested fences: 4-backtick outer block containing a json block
        assert_eq!(
            a("````markdown\nexample:\n```json\n{\"a\":8}\n```\n````"),
            8
        );
        // 9 a non-json block first is skipped
        assert_eq!(a("```python\nprint(1)\n```\n```json\n{\"a\":9}\n```"), 9);
        // 10 CRLF line endings
        assert_eq!(a("text\r\n```json\r\n{\"a\":10}\r\n```\r\n"), 10);
        // 11 an array block is not an object; the later object wins
        assert_eq!(a("```json\n[1,2]\n```\n```json\n{\"a\":11}\n```"), 11);
        // 12 unclosed fence at end of a truncated reply still yields the object
        assert_eq!(a("```json\n{\"a\":12}"), 12);
        // 13 indented fence
        assert_eq!(a("  ```json\n  {\"a\":13}\n  ```"), 13);
        // 14 reply file saved with a UTF-8 BOM (fenced and bare)
        assert_eq!(a("\u{feff}```json\n{\"a\":14}\n```"), 14);
        assert_eq!(a("\u{feff}{\"a\":15}"), 15);
    }

    #[test]
    fn extraction_failures() {
        assert!(extract_json("no json here").is_err());
        // trailing commas are invalid JSON
        assert!(extract_json("```json\n{\"a\":1,}\n```").is_err());
        // only an array
        assert!(extract_json("```json\n[1,2]\n```").is_err());
        // json inside a non-json-labelled block is not taken
        assert!(extract_json("```yaml\n{\"a\":1}\n```").is_err());
    }

    #[test]
    fn project_state_depth_cap_languages_manifests() {
        let files: Vec<String> = [
            "pyproject.toml",
            "mini/core.py",
            "a/b/c/d/e.rs",
            ".nox/x",
            "README.md",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let st = ProjectState::from_files("g", &files, Some(&"x".repeat(3000)));
        assert_eq!(
            st.tree,
            vec!["README.md", "a/b/c/", "mini/core.py", "pyproject.toml"]
        );
        assert_eq!(st.languages, vec!["python", "rust"]);
        assert_eq!(st.manifests, vec!["pyproject.toml"]);
        assert_eq!(st.readme.as_ref().unwrap().len(), 2000);

        let many: Vec<String> = (0..250).map(|i| format!("f{i:03}.py")).collect();
        let st = ProjectState::from_files("g", &many, None);
        assert_eq!(st.tree.len(), 200);
        assert!(st.tree_truncated);
        assert!(st.render().contains("truncated at 200"));
    }

    #[test]
    fn schema_validation_reports_paths() {
        let errs = validate_schema(
            &nox_protocol::design_schema(),
            &serde_json::json!({"design_version": "one"}),
        );
        assert!(!errs.is_empty());
        assert!(errs.iter().all(|e| e.code == "SCHEMA"));
        assert!(errs.iter().any(|e| e.path == "/design_version"), "{errs:?}");
    }

    #[test]
    fn templates_have_no_bom_and_closed_fences() {
        for t in [
            DESIGN_TEMPLATE,
            DECOMPOSE_TEMPLATE,
            SPLIT_TEMPLATE,
            REPLAN_TEMPLATE,
            include_str!("../../../prompts/planner_critique_v1.md"),
        ] {
            let head = t.lines().next().unwrap_or("");
            assert!(!t.starts_with('\u{feff}'), "BOM in {head}");
            let fences = t
                .lines()
                .filter(|l| l.trim_start().starts_with("```"))
                .count();
            assert_eq!(fences % 2, 0, "unclosed fence in {head}");
        }
    }

    #[test]
    fn repair_prompt_contains_errors_and_instruction() {
        let p = repair_prompt(
            "R1-design-1",
            Some(&serde_json::json!({"x":1})),
            &[LintMsg::new("D5", "", "acceptance has no entries")],
            2,
        );
        assert!(p.contains("round 2"));
        assert!(p.contains("code=D5 path=- message=acceptance has no entries"));
        assert!(p.contains("\"x\": 1"));
        assert!(p.ends_with("Return the full corrected JSON in one ```json block.\n"));
    }
}
