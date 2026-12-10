//! Catalog of everything a subagent source offers, read generically so that agents, skills and
//! commands added upstream later are picked up without a code change:
//!
//! - agents: `agents/**/*.md` or `agent/**/*.md` (fallback: `*.md` at the root, minus README etc.);
//! - skills: `skills/<id>/SKILL.md` or `skill/<id>/SKILL.md`, with everything else in that directory;
//! - commands: `commands/*.md` or `command/*.md`.
//!
//! Frontmatter is a small YAML subset read leniently: a BOM and CRLF are accepted, scalar values
//! are unquoted, block values (nested maps, lists) are kept as raw text, and unknown keys are kept
//! in `extra` instead of being rejected.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// `key → value` from a frontmatter block; block values are the raw indented lines.
pub type Fields = BTreeMap<String, String>;

/// Split `text` into (frontmatter fields, body).
pub fn split_frontmatter(text: &str) -> (Fields, String) {
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let mut fields = Fields::new();
    let Some(rest) = text.strip_prefix("---\n") else {
        return (fields, text.trim().to_string());
    };
    // empty frontmatter first: else the next `---` (a rule inside the body) closes it
    let (front, body) = if let Some(after) = rest.strip_prefix("---") {
        ("", after.trim_start_matches('-'))
    } else {
        match rest.find("\n---") {
            Some(end) => {
                let after = &rest[end + 4..];
                let body = after.split_once('\n').map(|(_, b)| b).unwrap_or("");
                (&rest[..end], body)
            }
            None => return (fields, text.trim().to_string()),
        }
    };
    let mut key: Option<String> = None;
    for line in front.lines() {
        let top_level = !line.starts_with([' ', '\t', '-']) && !line.trim().is_empty();
        if let (true, Some((k, v))) = (top_level, line.split_once(':')) {
            let k = k.trim().to_string();
            fields.insert(k.clone(), unquote(v.trim()));
            key = Some(k);
        } else if let Some(k) = &key {
            let e = fields.entry(k.clone()).or_default();
            if !e.is_empty() {
                e.push('\n');
            }
            e.push_str(line);
        }
    }
    (fields, body.trim().to_string())
}

fn unquote(v: &str) -> String {
    let v = v.trim();
    for q in ['"', '\''] {
        if v.len() >= 2 && v.starts_with(q) && v.ends_with(q) {
            return v[1..v.len() - 1].to_string();
        }
    }
    v.to_string()
}

/// A list value: inline `a, b`, `[a, b]`, or block `- a` lines.
pub fn list_value(v: &str) -> Vec<String> {
    let v = v.trim().trim_start_matches('[').trim_end_matches(']');
    v.split(['\n', ','])
        .map(|s| {
            s.trim()
                .trim_start_matches('-')
                .trim()
                .trim_matches(['"', '\'', '`'])
                .to_string()
        })
        .filter(|s| !s.is_empty() && !s.contains(':'))
        .collect()
}

fn hash(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex()[..16].to_string()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Agent {
    pub id: String,
    pub description: String,
    /// upstream `mode` (`subagent`, `primary`, `all`), informational
    pub mode: String,
    /// skill ids the charter declares
    pub skills: Vec<String>,
    pub body: String,
    /// frontmatter keys NOX does not interpret, kept verbatim
    pub extra: Fields,
    /// path relative to the source root (absolute for IDE agents)
    pub path: String,
    pub hash: String,
    /// `x-agents` or the IDE table entry it was found in
    pub origin: String,
    /// backend profile that already loads this agent by name (IDE agents in a user-level
    /// directory); empty → NOX installs it or puts it in the prompt
    pub native: String,
}

/// Parse one agent charter.
pub fn parse_agent(id: &str, text: &str) -> Agent {
    let (mut f, body) = split_frontmatter(text);
    let description = f.remove("description").unwrap_or_default();
    let mode = f.remove("mode").unwrap_or_default();
    let mut skills = f
        .remove("skills")
        .map(|v| list_value(&v))
        .unwrap_or_default();
    if skills.is_empty() {
        // X-agents states its loadout in the body: `- Skills: clean-code, git-ops`
        if let Some(l) = body.lines().find_map(|l| {
            l.trim()
                .trim_start_matches(['-', '*'])
                .trim()
                .strip_prefix("Skills:")
        }) {
            skills = list_value(l);
        }
    }
    let _ = f.remove("name");
    Agent {
        id: id.to_string(),
        description,
        mode,
        skills,
        body,
        extra: f,
        path: String::new(),
        hash: hash(text.as_bytes()),
        origin: String::new(),
        native: String::new(),
    }
}

impl Agent {
    pub fn opencode_agent_name(&self) -> String {
        format!("nox-{}", self.id)
    }

    /// OpenCode agent file. The upstream frontmatter is replaced: `mode: subagent` cannot be
    /// selected with `opencode run --agent`, and unknown keys may fail OpenCode's config schema.
    pub fn opencode_agent_file(&self) -> String {
        let desc = self.description.replace('\n', " ");
        format!(
            "---\ndescription: {}\nmode: primary\n---\n\n{}\n",
            if desc.is_empty() { &self.id } else { &desc },
            self.body.trim()
        )
    }

    /// The "Owns:" / "Mission:" lines of an X-agents charter (used for role matching).
    pub fn duties(&self) -> String {
        self.body
            .lines()
            .filter(|l| {
                let l = l.to_lowercase();
                l.contains("owns") || l.contains("mission") || l.contains("you do")
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skill {
    pub id: String,
    pub description: String,
    /// `SKILL.md` body
    pub body: String,
    /// absolute directory of the skill (SKILL.md plus references, scripts, ...)
    pub dir: PathBuf,
    pub path: String,
    pub hash: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandDef {
    pub id: String,
    pub description: String,
    /// agent the command delegates to, if any
    pub agent: String,
    pub body: String,
    pub path: String,
    pub hash: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Catalog {
    pub root: PathBuf,
    pub agents: Vec<Agent>,
    pub skills: Vec<Skill>,
    pub commands: Vec<CommandDef>,
}

/// Markdown files that document a directory rather than define an agent.
const DOCS: [&str; 4] = ["readme", "license", "changelog", "contributing"];
/// At the source root also the tool instruction files.
const ROOT_DOCS: [&str; 3] = ["agents", "claude", "gemini"];

fn md_files(dir: &Path, recursive: bool, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.starts_with('.') {
            continue;
        }
        if p.is_dir() {
            if recursive {
                md_files(&p, true, out);
            }
        } else if p.extension().and_then(|x| x.to_str()) == Some("md") {
            out.push(p);
        }
    }
}

/// `n` is a single file-name segment on every OS: no separators, no `.` or `..`.
fn one_segment(n: &str) -> bool {
    !n.is_empty() && n != "." && n != ".." && !n.contains(['/', '\\', ':'])
}

fn first_dir(root: &Path, names: &[&str]) -> Option<PathBuf> {
    names.iter().map(|n| root.join(n)).find(|p| p.is_dir())
}

fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root)
        .unwrap_or(p)
        .to_string_lossy()
        .replace('\\', "/")
}

fn stem(p: &Path) -> String {
    p.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string()
}

/// Hash of a directory's files (names and contents), for change detection.
fn dir_hash(dir: &Path) -> String {
    fn walk(d: &Path, base: &Path, h: &mut blake3::Hasher) {
        let Ok(rd) = std::fs::read_dir(d) else {
            return;
        };
        let mut v: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        v.sort();
        for p in v {
            if p.is_dir() {
                walk(&p, base, h);
            } else if let Ok(b) = std::fs::read(&p) {
                h.update(rel(base, &p).as_bytes());
                h.update(&b);
            }
        }
    }
    let mut h = blake3::Hasher::new();
    walk(dir, dir, &mut h);
    h.finalize().to_hex()[..16].to_string()
}

impl Catalog {
    /// Read everything under `root`. Duplicate ids keep the first path in sorted order.
    pub fn scan(root: &Path) -> Catalog {
        let mut c = Catalog {
            root: root.to_path_buf(),
            ..Default::default()
        };
        match first_dir(root, &["agents", "agent"]) {
            Some(d) => c.add_agents(root, &d, true, "x-agents"),
            None => c.add_agents(root, root, false, "x-agents"),
        }
        if let Some(d) = first_dir(root, &["skills", "skill"]) {
            c.add_skills(root, &d);
        }
        if let Some(d) = first_dir(root, &["commands", "command"]) {
            let mut files = vec![];
            md_files(&d, false, &mut files);
            for p in files {
                let Ok(text) = std::fs::read_to_string(&p) else {
                    continue;
                };
                let (mut f, body) = split_frontmatter(&text);
                c.commands.push(CommandDef {
                    id: stem(&p),
                    description: f.remove("description").unwrap_or_default(),
                    agent: f.remove("agent").unwrap_or_default(),
                    body,
                    path: rel(root, &p),
                    hash: hash(text.as_bytes()),
                });
            }
        }
        c
    }

    /// Agents in `dir` (paths relative to `base`); ids already present are kept.
    pub fn add_agents(&mut self, base: &Path, dir: &Path, recursive: bool, origin: &str) {
        let mut files = vec![];
        md_files(dir, recursive, &mut files);
        if dir == base && !recursive {
            files.retain(|p| !ROOT_DOCS.contains(&stem(p).to_lowercase().as_str()));
        }
        files.retain(|p| !DOCS.contains(&stem(p).to_lowercase().as_str()));
        for p in files {
            let id = stem(&p);
            if id.is_empty() || self.agents.iter().any(|a| a.id == id) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&p) else {
                continue;
            };
            let mut a = parse_agent(&id, &text);
            a.path = rel(base, &p);
            a.origin = origin.to_string();
            self.agents.push(a);
        }
    }

    /// Skills `dir/<id>/SKILL.md`; ids already present are kept.
    pub fn add_skills(&mut self, base: &Path, dir: &Path) {
        let mut dirs: Vec<PathBuf> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.join("SKILL.md").is_file())
            .collect();
        dirs.sort();
        for sd in dirs {
            let Ok(text) = std::fs::read_to_string(sd.join("SKILL.md")) else {
                continue;
            };
            let (mut f, body) = split_frontmatter(&text);
            let dir_name = sd
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string();
            // the id becomes a directory under the backend's skills dir, so a `name:` that is not
            // one plain path segment (`../../x`, `a/b`) falls back to the directory name
            let id = f
                .remove("name")
                .filter(|n| one_segment(n))
                .unwrap_or(dir_name);
            if self.skills.iter().any(|s| s.id == id) {
                continue;
            }
            self.skills.push(Skill {
                id,
                description: f.remove("description").unwrap_or_default(),
                body,
                path: rel(base, &sd),
                hash: dir_hash(&sd),
                dir: sd,
            });
        }
    }

    pub fn agent(&self, id: &str) -> Option<&Agent> {
        self.agents.iter().find(|a| a.id == id)
    }

    pub fn skill(&self, id: &str) -> Option<&Skill> {
        self.skills.iter().find(|s| s.id == id)
    }

    pub fn command(&self, id: &str) -> Option<&CommandDef> {
        self.commands.iter().find(|c| c.id == id)
    }

    /// `kind:id → content hash` for every entry.
    pub fn entries(&self) -> BTreeMap<String, String> {
        let mut m = BTreeMap::new();
        for a in &self.agents {
            m.insert(format!("agent:{}", a.id), a.hash.clone());
        }
        for s in &self.skills {
            m.insert(format!("skill:{}", s.id), s.hash.clone());
        }
        for c in &self.commands {
            m.insert(format!("command:{}", c.id), c.hash.clone());
        }
        m
    }

    /// One hash over all entries (recorded in the lock).
    pub fn hash(&self) -> String {
        let mut h = blake3::Hasher::new();
        for (k, v) in self.entries() {
            h.update(k.as_bytes());
            h.update(v.as_bytes());
        }
        h.finalize().to_hex()[..16].to_string()
    }

    pub fn is_empty(&self) -> bool {
        self.agents.is_empty() && self.skills.is_empty() && self.commands.is_empty()
    }
}

/// What changed between two catalogs (`kind:id` entries).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Diff {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub changed: Vec<String>,
}

impl Diff {
    pub fn between(old: &Catalog, new: &Catalog) -> Diff {
        Diff::between_entries(&old.entries(), &new.entries())
    }

    pub fn between_entries(a: &BTreeMap<String, String>, b: &BTreeMap<String, String>) -> Diff {
        Diff {
            added: b.keys().filter(|k| !a.contains_key(*k)).cloned().collect(),
            removed: a.keys().filter(|k| !b.contains_key(*k)).cloned().collect(),
            changed: b
                .iter()
                .filter(|(k, v)| a.get(*k).map(|o| o != *v).unwrap_or(false))
                .map(|(k, _)| k.clone())
                .collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::split_frontmatter;

    #[test]
    fn empty_frontmatter_keeps_a_body_with_a_rule() {
        let (f, body) = split_frontmatter("---\n---\nIntro\n---\nMore\n");
        assert!(f.is_empty());
        assert_eq!(body, "Intro\n---\nMore");
        let (f, body) = split_frontmatter("---\nname: a\n---\nIntro\n---\nMore\n");
        assert_eq!(f["name"], "a");
        assert_eq!(body, "Intro\n---\nMore");
    }
}
