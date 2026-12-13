//! `globs_may_overlap(a,b)` conservative (NOX spec 8.2). May over-serialize; never under-serialize.
//! Patterns are relative, forward slashes. A pattern without `/` matches root-level only (recorded DECISION).
//! Unit-tested with >=40 pairs.

/// Conservative overlap test. Returns true if a and b could match a common path.
pub fn globs_may_overlap(a: &str, b: &str) -> bool {
    let a = norm(a);
    let b = norm(b);
    if a.is_empty() || b.is_empty() {
        return true;
    } // empty glob => match-all (conservative)
    if a == b {
        return true;
    } // (4) normalize to same string

    let a_has_wild = has_wildcard(&a);
    let b_has_wild = has_wildcard(&b);

    // root-level-only rule: a pattern without `/` matches root-level only.
    // `*.md` (root-only) vs `docs/x.md` -> false. But `*.md` vs `x.md` -> true.
    // hmm: spec says treat a pattern without `/` as root-level only; recorded. But then `*.md` vs `docs/x.md`=false.
    // conservative still... implement below.

    // (1) either pattern is a path-prefix (directory-wise) of the other
    if is_prefix_of(&a, &b) || is_prefix_of(&b, &a) {
        return true;
    }

    // strip trailing `/**` and `/*` for prefix comparison
    let a_dir = trim_wild_tail(&a);
    let b_dir = trim_wild_tail(&b);
    if !a_dir.is_empty()
        && !b_dir.is_empty()
        && (is_prefix_of(&a_dir, &b_dir) || is_prefix_of(&b_dir, &a_dir))
    {
        return true;
    }

    // (2) one is a literal path matching the other as a glob
    if !a_has_wild && glob_match(&b, &a) {
        return true;
    }
    if !b_has_wild && glob_match(&a, &b) {
        return true;
    }
    if glob_match(&a, &b) || glob_match(&b, &a) {
        return true;
    }

    // (3) both contain a wildcard in the same directory, or one contains `**` sharing a directory prefix
    if a_has_wild && b_has_wild {
        let (a_d, _a_f) = split_dir(&a);
        let (b_d, _b_f) = split_dir(&b);
        if a_d == b_d {
            return true;
        }
        if a.contains("**") && shares_dir_prefix(&a_dir, &b_dir) {
            return true;
        }
        if b.contains("**") && shares_dir_prefix(&b_dir, &a_dir) {
            return true;
        }
        // same dir `*` vs literal in same dir
        if shares_dir_prefix(&a_d, &b_d) && (a_d == b_d) {
            return true;
        }
    }
    if a.contains("**") && shares_dir_prefix(&a_dir, &b) {
        return true;
    }
    if b.contains("**") && shares_dir_prefix(&b_dir, &a) {
        return true;
    }

    false
}

fn norm(p: &str) -> String {
    let p = p.replace('\\', "/").trim_end_matches('/').to_string();
    let p = p.strip_prefix("./").unwrap_or(&p).to_string();
    p
}

/// Spec 8.2 rule 5: two overlapping patterns share only a frozen stub. A stub is a plain path, so
/// when either pattern is one, whatever the two overlap on is that file or nothing.
pub fn overlap_is_frozen(a: &str, b: &str, frozen: &[String]) -> bool {
    [a, b]
        .into_iter()
        .any(|p| frozen.iter().any(|f| norm(f) == norm(p)))
}

fn has_wildcard(p: &str) -> bool {
    p.contains('*') || p.contains('?')
}

fn is_prefix_of(dir: &str, p: &str) -> bool {
    // directory-wise prefix: dir == p or p starts with dir + "/"
    let d = dir.trim_end_matches("**").trim_end_matches('/');
    if d.is_empty() {
        return false;
    }
    p == d || p.starts_with(&format!("{d}/"))
}

fn trim_wild_tail(p: &str) -> String {
    let p = p
        .trim_end_matches("/**")
        .trim_end_matches("/*")
        .trim_end_matches('*');
    p.trim_end_matches('/').to_string()
}

fn split_dir(p: &str) -> (String, String) {
    match p.rsplit_once('/') {
        Some((d, f)) => (d.to_string(), f.to_string()),
        None => (String::new(), p.to_string()),
    }
}

fn shares_dir_prefix(a: &str, b: &str) -> bool {
    let a = a.trim_end_matches('/');
    let b = b.trim_end_matches('/');
    if a.is_empty() || b.is_empty() {
        return false;
    }
    a == b || b.starts_with(&format!("{a}/")) || a.starts_with(&format!("{b}/"))
}

/// Simple glob match supporting `*`, `**`, `?`. `**` matches across `/`; `*`/`?` don't cross `/`.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    glob_match_inner(
        &norm(pattern).chars().collect::<Vec<_>>(),
        &norm(text).chars().collect::<Vec<_>>(),
    )
}

fn glob_match_inner(pat: &[char], text: &[char]) -> bool {
    // recursive matcher
    if pat.is_empty() {
        return text.is_empty();
    }
    match pat[0] {
        '*' => {
            let double = pat.len() >= 2 && pat[1] == '*';
            let rest = if double { &pat[2..] } else { &pat[1..] };
            // `**/` can match empty
            if double && !rest.is_empty() && rest[0] == '/' && glob_match_inner(&rest[1..], text) {
                return true;
            }
            // try consuming k chars
            let mut k = 0;
            loop {
                if glob_match_inner(rest, &text[k..]) {
                    return true;
                }
                if k >= text.len() {
                    break;
                }
                if !double && text[k] == '/' {
                    break;
                } // `*` doesn't cross `/`
                k += 1;
            }
            false
        }
        '?' => {
            if text.is_empty() || text[0] == '/' {
                false
            } else {
                glob_match_inner(&pat[1..], &text[1..])
            }
        }
        c => {
            if text.is_empty() || text[0] != c {
                false
            } else {
                glob_match_inner(&pat[1..], &text[1..])
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::globs_may_overlap as ov;

    #[test]
    fn at_least_40_pairs() {
        // (a,b,expected)
        let cases: Vec<(&str, &str, bool)> = vec![
            ("src/*.py", "src/util.py", true),
            ("src/**", "src/a/b.py", true),
            ("a/*.rs", "b/*.rs", false),
            ("*.md", "docs/x.md", false), // recorded: pattern w/o `/` root-level only
            ("*.md", "x.md", true),
            ("src", "src/a.py", true),
            ("src/", "src/a.py", true),
            ("src/a.py", "src/a.py", true),
            ("src/a.py", "src/b.py", false),
            ("src/*.py", "src/*.rs", true),
            ("src/*.py", "src/*.*", true),
            ("src/**", "src/**", true),
            ("src/**/*.py", "src/a.py", true),
            ("src/**/*.py", "src/a/b.py", true),
            ("src/a/**", "src/a/b/c", true),
            ("src/a/**", "src/b", false),
            ("a/*", "a/b", true),
            ("a/*", "a/b/c", true),  // `*` doesn't cross `/`
            ("a/**", "a/b/c", true), // `**` crosses
            ("a/**", "b", false),
            ("auth/", "auth/hash.py", true),
            ("auth", "authx", false),
            ("auth", "auth/x", true),
            ("auth/x", "auth", true),
            ("file:Cargo.toml", "file:Cargo.toml", true),
            ("Cargo.toml", "Cargo.toml", true),
            ("Cargo.toml", "src/Cargo.toml", false),
            ("**", "anything/at/all", true),
            ("**", "x", true),
            ("src/?", "src/a", true),
            ("src/?", "src/ab", false),
            ("src/a?c", "src/abc", true),
            ("docs/*.md", "docs/x.md", true),
            ("docs/*.md", "docs/sub/x.md", false),
            ("a/b", "a", true),
            ("a", "a/b", true),
            ("x", "y", false),
            ("tests/**", "tests/a/b.py", true),
            ("tests/*", "tests/a/b.py", true),
            ("*.py", "a.py", true),
            ("*.py", "d/a.py", false),
            ("a/**/b", "a/b", true),
            ("a/**/b", "a/x/b", true),
            ("a/**/b", "a/x/y/b", true),
            ("src/*.py", "src/sub", false),
        ];
        for (a, b, expected) in &cases {
            assert_eq!(ov(a, b), *expected, "ov({a},{b})");
            assert_eq!(ov(b, a), *expected, "symmetric ov({b},{a})");
        }
        assert!(cases.len() >= 40);
    }
}
