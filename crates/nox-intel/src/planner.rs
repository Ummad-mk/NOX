//! `nox-intel::planner`: `Planner` trait + `ManualPaste` provider + reply extractor + repair generator.
//! (NOX spec Phase 3 + 2.3.4 + Appendix A.) **Appendix A prompt CONTENT not provided** — see prompts/ + OPEN_QUESTIONS.

use nox_protocol::PlannerKind;
use serde::{Deserialize, Serialize};

/// A pending planner request. `prompt` written to `.nox/prompts/<request_id>.md`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PendingRequest {
    pub request_id: String,
    pub kind: PlannerKind,
    pub prompt: String,
    /// embedded JSON Schema text for the reply
    pub schema: String,
    pub prompt_template_version: String,
}

/// `Planner` trait (NOX spec Phase 3).
pub trait Planner {
    fn request(&mut self, kind: PlannerKind, prompt: &str) -> PendingRequest;
}

/// `ManualPaste` provider: no model API. Writes prompt file; caller pastes reply; `nox plan --reply`.
/// Offline; nothing bound to any model/tool. (NOX spec Phase 3 + offline.)
pub struct ManualPaste {
    pub request_id_counter: u64,
    pub schema: String,
}

impl ManualPaste {
    pub fn new(schema: String) -> Self {
        Self {
            request_id_counter: 0,
            schema,
        }
    }
}

impl Planner for ManualPaste {
    fn request(&mut self, kind: PlannerKind, prompt: &str) -> PendingRequest {
        self.request_id_counter += 1;
        let request_id = format!("req-{:06}", self.request_id_counter);
        let kind_str = format!("{kind:?}").to_lowercase();
        let body = format!(
            "{prompt}\n\n---\nReturn ONLY one JSON object in a ```json code block.\nJSON Schema:\n{schema}",
            schema = self.schema
        );
        PendingRequest {
            request_id,
            kind,
            prompt: body,
            schema: self.schema.clone(),
            prompt_template_version: format!("planner_{kind_str}_v1"),
        }
    }
}

/// Exact instruction printed for manual paste (NOX spec Phase 3 req1).
pub const MANUAL_PASTE_INSTRUCTION: &str =
    "Paste this file's content into your AI chat, then run: `nox plan --reply <file>`";

/// **Reply extraction (exact algorithm, NOX spec Phase 3 req2):**
/// (a) read reply; (b) find all fenced code blocks; (c) pick FIRST block whose info string is `json` or empty
/// and whose content parses as a JSON object; (d) if none, try parsing whole text as JSON; (e) if still none
/// -> `NO_JSON_FOUND` with repair prompt "Return ONLY the JSON object in one ```json code block."
/// (f) raw reply stored as artifact regardless. Pure.
pub fn extract_json(reply: &str) -> Result<serde_json::Value, NoJsonFound> {
    // (b) find all fenced code blocks ```info ... ```
    let blocks = find_fenced_blocks(reply);
    // (c) first json-or-empty block parsing as a JSON object
    for (info, content) in &blocks {
        let info_l = info.trim().to_ascii_lowercase();
        if info_l.is_empty() || info_l == "json" {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(content.trim()) {
                if v.is_object() {
                    return Ok(v);
                }
            }
        }
    }
    // hmm: spec says first block whose info is json/empty AND parses as object; "two blocks first invalid JSON second valid -> picks first *parsable object*".
    // re-scan ALL json/empty blocks picking first parsable object (covers first-invalid-then-valid).
    for (info, content) in &blocks {
        let info_l = info.trim().to_ascii_lowercase();
        if (info_l.is_empty() || info_l == "json") && content.trim_start().starts_with('{') {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(content.trim()) {
                if v.is_object() {
                    return Ok(v);
                }
            }
        }
    }
    // (d) whole text as JSON
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(reply.trim()) {
        if v.is_object() {
            return Ok(v);
        }
    }
    Err(NoJsonFound)
}

/// Find all fenced code blocks. Supports nested fences via longer outer fence. Returns (info, content).
pub fn find_fenced_blocks(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim_start();
        // fence open: ``` or ```` etc
        if let Some(fence_len) = fence_len(trimmed) {
            let info = trimmed[fence_len..].trim().to_string();
            let mut content = String::new();
            let mut j = i + 1;
            let mut closed = false;
            while j < lines.len() {
                let l = lines[j];
                let lt = l.trim();
                // close: fence of >= fence_len backticks, nothing else
                if is_fence_close(lt, fence_len) {
                    closed = true;
                    break;
                }
                content.push_str(l);
                content.push('\n');
                j += 1;
            }
            // strip trailing newline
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoJsonFound;
pub const NO_JSON_FOUND: &str = "NO_JSON_FOUND";
pub const REPAIR_NO_JSON: &str = "Return ONLY the JSON object in one ```json code block.";

/// Repair prompt file `.nox/prompts/<request_id>-repair<n>.md`:
/// previous JSON + error list (code,path,message) + "Return the full corrected JSON in one ```json block".
pub fn repair_prompt(request_id: &str, previous_json: &str, errors: &[LintMsg], n: u32) -> String {
    let mut s = format!("# repair {request_id} round {n}\n\nPrevious JSON:\n```json\n{previous_json}\n```\n\nErrors:\n");
    for e in errors {
        s.push_str(&format!(
            "- code={} path={} message={}\n",
            e.code, e.path, e.message
        ));
    }
    s.push_str("\nReturn the full corrected JSON in one ```json block.\n");
    s
}

#[derive(Clone, Debug)]
pub struct LintMsg {
    pub code: String,
    pub path: String,
    pub message: String,
}

/// `.nox/prompts/<request_id>.md` prompt path. (Phase 3; `.nox/prompts`.)
pub fn prompt_path(project_root: &std::path::Path, request_id: &str) -> std::path::PathBuf {
    project_root
        .join(".nox")
        .join("prompts")
        .join(format!("{request_id}.md"))
}
pub fn reply_path(project_root: &std::path::Path, request_id: &str) -> std::path::PathBuf {
    project_root
        .join(".nox")
        .join("replies")
        .join(format!("{request_id}.md"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_first_json_object_block() {
        // JSON in a block
        assert!(extract_json("here:\n```json\n{\"a\":1}\n```").unwrap()["a"] == 1);
        // JSON without fence
        assert!(extract_json("{\"a\":2}").unwrap()["a"] == 2);
        // prose + block
        assert!(extract_json("blah\n```json\n{\"a\":3}\n```\nmore").unwrap()["a"] == 3);
        // two blocks first valid
        assert!(
            extract_json("```json\n{\"a\":4}\n```\n```json\n{\"a\":9}\n```").unwrap()["a"] == 4
        );
        // first invalid JSON, second valid -> picks first PARSABLE object
        assert!(extract_json("```json\n{oops}\n```\n```json\n{\"a\":5}\n```").unwrap()["a"] == 5);
        // block labelled JSON
        assert!(extract_json("```JSON\n{\"a\":6}\n```").unwrap()["a"] == 6);
        // empty info block
        assert!(extract_json("```\n{\"a\":7}\n```").unwrap()["a"] == 7);
    }

    #[test]
    fn no_json_found() {
        assert!(extract_json("no json here").is_err());
        // trailing commas -> error
        assert!(extract_json("```json\n{\"a\":1,}\n```").is_err());
        // non-object -> not object
        assert!(extract_json("```json\n[1,2]\n```").is_err());
    }
}
