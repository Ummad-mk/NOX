//! Error normalization (NOX spec 2.11.4, exact ordered). Produces normalized_strict + normalized_loose.
//! signature_strict = blake3(class + "\n" + strict_excerpt); signature_loose = blake3(class + "\n" + loose_excerpt).

use regex::Regex;

fn re(pat: &str) -> Regex {
    Regex::new(pat).expect("static regex")
}

/// Ordered normalization pipeline. `raw` = captured stdout+stderr (UTF-8 lossy upstream).
pub fn normalize(raw: &str, strict: bool) -> String {
    let mut s = strip_ansi(raw);
    // 2. `.nox/worktrees/<anything up to next / or whitespace>` -> <WT>
    s = re(r"\.nox/worktrees/[^/\s]+")
        .replace_all(&s, "<WT>")
        .to_string();
    // 3. absolute paths POSIX `/…` + Windows `C:\…` -> <PATH> (full path replaced; basenames tracked separately)
    s = re(r#"(?x)(?:[A-Za-z]:[\\/]|/)(?:[^\s:;,'\")\]\}<>]+)"#)
        .replace_all(&s, "<PATH>")
        .to_string();
    // 5. hex addresses 0x..., UUIDs, hex runs 7-40
    s = re(r"0x[0-9a-fA-F]+").replace_all(&s, "<ADDR>").to_string();
    s = re(r"(?i)[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")
        .replace_all(&s, "<UUID>")
        .to_string();
    s = re(r"\b[0-9a-fA-F]{7,40}\b")
        .replace_all(&s, "<HASH>")
        .to_string();
    // 6. ISO timestamps + HH:MM:SS(.f)? -> <TS>; durations N(ms|s|sec|seconds) -> <DUR>
    s = re(r"\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}:\d{2}(\.\d+)?(Z|[+-]\d{2}:?\d{2})?")
        .replace_all(&s, "<TS>")
        .to_string();
    s = re(r"\d{2}:\d{2}:\d{2}(\.\d+)?")
        .replace_all(&s, "<TS>")
        .to_string();
    s = re(r"(?i)\d+(\.\d+)?\s?(ms|s|sec|seconds)\b")
        .replace_all(&s, "<DUR>")
        .to_string();
    // 4. `:\d+(:\d+)?` -> `:<N>`; `line \d+` -> `line <N>`
    s = re(r":\d+(:\d+)?").replace_all(&s, ":<N>").to_string();
    s = re(r"(?i)\bline \d+")
        .replace_all(&s, "line <N>")
        .to_string();
    // 7. collapse whitespace runs; trim each line
    let lines: Vec<String> = s
        .lines()
        .map(|l| re(r"\s+").replace_all(l, " ").trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    let mut out = lines.join("\n");
    if !strict {
        // 8. loose: quoted spans '…' "…" `…` -> <STR>; standalone integers -> <N>
        out = re(r#"'[^']*'|"[^"]*"|`[^`]*`"#)
            .replace_all(&out, "<STR>")
            .to_string();
        out = re(r"\b\d+\b").replace_all(&out, "<N>").to_string();
    }
    out
}

pub fn strip_ansi(s: &str) -> String {
    // ANSI escape sequences (CSI etc.)
    re(r"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07]*\x07|\x1b.")
        .replace_all(s, "")
        .to_string()
}

/// Basenames extracted from raw text (stored in `tags`, used for lesson filtering).
pub fn basenames(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let re_path = re(r"(?x)([A-Za-z]:[\\/]|/)?([\w.-]+(?:[\\/][\w.-]+)*)");
    for cap in re_path.captures_iter(raw) {
        let full = cap.get(0).map(|m| m.as_str()).unwrap_or("");
        let base = full.rsplit(['/', '\\']).next().unwrap_or("").to_string();
        if !base.is_empty() && base.contains('.') && !out.contains(&base) {
            out.push(base);
        }
    }
    out
}

/// `signature_strict = blake3(class + "\n" + strict_excerpt)`.
pub fn signature_strict(class: &str, strict_excerpt: &str) -> String {
    blake3::hash(format!("{class}\n{strict_excerpt}").as_bytes())
        .to_hex()
        .to_string()
}

/// `signature_loose = blake3(class + "\n" + loose_excerpt)`.
pub fn signature_loose(class: &str, loose_excerpt: &str) -> String {
    blake3::hash(format!("{class}\n{loose_excerpt}").as_bytes())
        .to_hex()
        .to_string()
}

/// Excerpt: first line matching `first_line_pattern` + up to 12 following non-empty lines; cap 1,200 chars.
/// Then strict/loose normalize. `first_line_pattern` may be empty (start at first non-empty line).
pub fn excerpt(raw: &str, first_line_pattern: &str) -> (String, String) {
    let lines: Vec<&str> = raw.lines().collect();
    let re = if first_line_pattern.is_empty() {
        None
    } else {
        Some(re(first_line_pattern))
    };
    let start = match &re {
        Some(rx) => lines.iter().position(|l| rx.is_match(l)).unwrap_or(0),
        None => lines.iter().position(|l| !l.trim().is_empty()).unwrap_or(0),
    };
    let mut picked: Vec<&str> = Vec::new();
    for l in lines.iter().skip(start) {
        if l.trim().is_empty() {
            continue;
        }
        picked.push(l);
        if picked.len() >= 13 {
            break; // first + up to 12 following non-empty
        }
    }
    let joined = picked.join("\n");
    let strict = truncate(&normalize(&joined, true), 1200);
    let loose = truncate(&normalize(&joined, false), 1200);
    (strict, loose)
}

fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        s.to_string()
    } else {
        s.chars().take(max).collect()
    }
}

pub const FAILURE_CLASS_NAMES: &[&str] = &[
    "SYNTAX",
    "TYPE",
    "TEST_ASSERT",
    "IMPORT_MISSING",
    "EDIT_APPLY_FAILED",
    "CONTRACT_MISMATCH",
    "CONTEXT_MISSING",
    "TASK_TOO_LARGE",
    "BOUNDARY_VIOLATION",
    "INTEGRATION_FAILURE",
    "ENV",
    "TIMEOUT",
    "OOM",
    "INFRA",
    "FLAKY",
    "UNKNOWN",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_error_different_paths_line_numbers_timestamps_same_strict() {
        let a = "SyntaxError: invalid syntax\n  File \"/a/b/c.py\", line 1";
        let b = "SyntaxError: invalid syntax\n  File \"C:\\x\\y\\c.py\", line 42";
        let ca = excerpt(a, "SyntaxError").0;
        let cb = excerpt(b, "SyntaxError").0;
        assert_eq!(ca, cb, "{ca} != {cb}");
        assert_eq!(
            signature_strict("SYNTAX", &ca),
            signature_strict("SYNTAX", &cb)
        );
    }

    #[test]
    fn strips_ansi_worktree_absolute() {
        let s = normalize(
            "\x1b[31merror\x1b[0m at .nox/worktrees/T1-a1/auth/hash.py:12:3 and /etc/passwd",
            true,
        );
        assert!(s.contains("<WT>"), "{s}");
        assert!(s.contains("<PATH>"), "{s}");
        assert!(!s.contains("\x1b"), "{s}");
    }
}
