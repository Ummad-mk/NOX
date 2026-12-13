//! O3 `signature` check: does the code still have the signature the design promised?
//!
//! The contract's `signature` text is wrapped into a tiny stub in the contract file's language and
//! read with the same tree-sitter extractor as the real file, so both sides go through one code
//! path. Compared: parameter names, types and defaults in order, the return type and the generics,
//! with whitespace between punctuation ignored. Not compared: visibility, `async`, decorators,
//! bodies, a Python `self` / `cls` receiver. Anything this cannot judge is `Skipped`, never `Pass` (spec 2.3.3).

use nox_protocol::{Contract, ContractKind};
use std::path::{Component, Path};
use tree_sitter::{Language, Node, Parser};

#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    /// one line: `expected: … / actual: …`, or why the symbol is missing
    Fail(String),
    Skipped(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lang {
    Python,
    Rust,
    Js,
    Ts,
    Tsx,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Param {
    name: String,
    ty: String,
    has_default: bool,
}

#[derive(Clone, Debug)]
struct Sig {
    name: String,
    /// enclosing class / impl / trait, for methods
    parent: Option<String>,
    generics: String,
    params: Vec<Param>,
    ret: String,
}

impl Sig {
    /// Same interface; `name` and `parent` only select the symbol.
    fn same(&self, o: &Sig) -> bool {
        self.generics == o.generics && self.params == o.params && self.ret == o.ret
    }

    fn show(&self) -> String {
        let params: Vec<String> = self
            .params
            .iter()
            .map(|p| {
                let mut s = p.name.clone();
                if !p.ty.is_empty() {
                    s.push_str(&format!(": {}", p.ty));
                }
                if p.has_default {
                    s.push_str(" = ..");
                }
                s
            })
            .collect();
        let mut s = String::new();
        if let Some(p) = &self.parent {
            s.push_str(&format!("{p}."));
        }
        s.push_str(&format!(
            "{}{}({})",
            self.name,
            self.generics,
            params.join(", ")
        ));
        if !self.ret.is_empty() {
            s.push_str(&format!(" -> {}", self.ret));
        }
        s
    }
}

/// Compare `contract.signature` with the symbol `contract.name` in `worktree/contract.file`.
pub fn check_signature(contract: &Contract, worktree: &Path) -> Verdict {
    if contract.kind != ContractKind::Function {
        return Verdict::Skipped(format!(
            "contract kind {:?} has no signature parser",
            contract.kind
        ));
    }
    let Some(lang) = lang_of(&contract.file) else {
        return Verdict::Skipped(format!("no signature parser for `{}`", contract.file));
    };
    let file = Path::new(&contract.file);
    if file.is_absolute() || file.components().any(|c| matches!(c, Component::ParentDir)) {
        return Verdict::Fail(format!(
            "contract file `{}` leaves the worktree",
            contract.file
        ));
    }
    let (parent, name) = split_name(&contract.name);
    let want = match expected(lang, &contract.signature, name) {
        Ok(w) => w,
        Err(e) => return Verdict::Skipped(e),
    };
    let src = match std::fs::read_to_string(worktree.join(file)) {
        Ok(s) => s,
        Err(_) => return Verdict::Fail(format!("file `{}` not found", contract.file)),
    };
    let Some(actual) = symbols(lang, &src) else {
        return Verdict::Skipped(format!("could not parse `{}`", contract.file));
    };
    let found: Vec<&Sig> = actual
        .iter()
        .filter(|s| s.name == name && s.parent.as_deref() == parent)
        .collect();
    let Some(first) = found.first() else {
        return Verdict::Fail(format!(
            "symbol `{}` not found in `{}`",
            contract.name, contract.file
        ));
    };
    if found.iter().any(|s| s.same(&want)) {
        Verdict::Pass
    } else {
        Verdict::Fail(format!(
            "expected: {} / actual: {}",
            want.show(),
            first.show()
        ))
    }
}

fn lang_of(path: &str) -> Option<Lang> {
    match path.rsplit('.').next()? {
        "py" => Some(Lang::Python),
        "rs" => Some(Lang::Rust),
        "js" | "jsx" | "mjs" | "cjs" => Some(Lang::Js),
        "ts" | "mts" | "cts" => Some(Lang::Ts),
        "tsx" => Some(Lang::Tsx),
        _ => None,
    }
}

fn grammar(l: Lang) -> Language {
    match l {
        Lang::Python => Language::new(tree_sitter_python::LANGUAGE),
        Lang::Rust => Language::new(tree_sitter_rust::LANGUAGE),
        Lang::Js => Language::new(tree_sitter_javascript::LANGUAGE),
        Lang::Ts => Language::new(tree_sitter_typescript::LANGUAGE_TYPESCRIPT),
        Lang::Tsx => Language::new(tree_sitter_typescript::LANGUAGE_TSX),
    }
}

/// `Class.method` / `Class::method` → (`Some("Class")`, `"method"`).
fn split_name(name: &str) -> (Option<&str>, &str) {
    match name.rfind(['.', ':']) {
        Some(i) => {
            let parent = name[..i].trim_end_matches(['.', ':']);
            (Some(parent).filter(|p| !p.is_empty()), &name[i + 1..])
        }
        None => (None, name),
    }
}

/// The design's signature as a `Sig`, read by wrapping it into a stub definition.
fn expected(lang: Lang, signature: &str, name: &str) -> Result<Sig, String> {
    const MODIFIERS: [&str; 16] = [
        "pub(crate)",
        "pub(super)",
        "pub",
        "export",
        "default",
        "async",
        "def",
        "fn",
        "function",
        "const",
        "static",
        "unsafe",
        "public",
        "private",
        "protected",
        "abstract",
    ];
    let mut s = signature.trim().trim_end_matches([';', '{', ':']).trim();
    loop {
        let before = s;
        for m in MODIFIERS {
            if let Some(rest) = s.strip_prefix(m) {
                if rest.starts_with(char::is_whitespace) {
                    s = rest.trim_start();
                }
            }
        }
        if s == before {
            break;
        }
    }
    // everything from the parameter list (or the generics) on; the name comes from the contract
    // (Python 3.12 puts the generics in `[…]`)
    let rest = s
        .find(['(', '<', '['])
        .map(|i| &s[i..])
        .ok_or("the contract signature has no parameter list")?;
    let stub = match lang {
        Lang::Python => format!("def {name}{rest}:\n    pass\n"),
        Lang::Rust => format!("fn {name}{rest} {{}}\n"),
        Lang::Js | Lang::Ts | Lang::Tsx => format!("function {name}{rest} {{}}\n"),
    };
    symbols(lang, &stub)
        .and_then(|v| v.into_iter().find(|f| f.name == name))
        .ok_or_else(|| format!("cannot read the contract signature `{signature}`"))
}

fn symbols(lang: Lang, src: &str) -> Option<Vec<Sig>> {
    let mut parser = Parser::new();
    parser.set_language(&grammar(lang)).ok()?;
    let tree = parser.parse(src, None)?;
    let mut out = Vec::new();
    walk(lang, tree.root_node(), src.as_bytes(), None, &mut out);
    Some(out)
}

/// Collect function-like nodes with their enclosing class; a function's body is not entered.
fn walk(lang: Lang, node: Node, src: &[u8], parent: Option<&str>, out: &mut Vec<Sig>) {
    if let Some(sig) = function_like(lang, node, src, parent) {
        out.push(sig);
        return;
    }
    let class = class_name(lang, node, src);
    let parent = class.as_deref().or(parent);
    let mut cur = node.walk();
    for child in node.named_children(&mut cur) {
        walk(lang, child, src, parent, out);
    }
}

fn text<'a>(n: Node, src: &'a [u8]) -> &'a str {
    n.utf8_text(src).unwrap_or("")
}

fn field_text(n: Node, field: &str, src: &[u8]) -> String {
    n.child_by_field_name(field)
        .map(|c| text(c, src).to_string())
        .unwrap_or_default()
}

fn class_name(lang: Lang, n: Node, src: &[u8]) -> Option<String> {
    let name = match (lang, n.kind()) {
        (Lang::Python, "class_definition") => field_text(n, "name", src),
        (Lang::Rust, "trait_item") => field_text(n, "name", src),
        (Lang::Rust, "impl_item") => {
            let t = field_text(n, "type", src);
            t.split('<').next().unwrap_or("").trim().to_string()
        }
        (Lang::Js | Lang::Ts | Lang::Tsx, "class_declaration" | "abstract_class_declaration") => {
            field_text(n, "name", src)
        }
        _ => return None,
    };
    Some(name).filter(|n| !n.is_empty())
}

fn function_like(lang: Lang, n: Node, src: &[u8], parent: Option<&str>) -> Option<Sig> {
    let (def, name) = match (lang, n.kind()) {
        (Lang::Python, "function_definition") => (n, field_text(n, "name", src)),
        (Lang::Rust, "function_item" | "function_signature_item") => {
            (n, field_text(n, "name", src))
        }
        (
            Lang::Js | Lang::Ts | Lang::Tsx,
            "function_declaration"
            | "generator_function_declaration"
            | "function_signature"
            | "method_definition",
        ) => (n, field_text(n, "name", src)),
        // `const f = (x) => …` / `const f = function (x) { … }`
        (Lang::Js | Lang::Ts | Lang::Tsx, "variable_declarator") => {
            let v = n.child_by_field_name("value")?;
            if !matches!(
                v.kind(),
                "arrow_function" | "function_expression" | "function"
            ) {
                return None;
            }
            (v, field_text(n, "name", src))
        }
        _ => return None,
    };
    if name.is_empty() {
        return None;
    }
    let mut params = match def.child_by_field_name("parameters") {
        Some(p) => params(p, src),
        // `x => …`
        None => def
            .child_by_field_name("parameter")
            .map(|p| {
                vec![Param {
                    name: norm(text(p, src)),
                    ty: String::new(),
                    has_default: false,
                }]
            })
            .unwrap_or_default(),
    };
    // designs write `add(user: User)` for a method that takes `self`: the receiver is not compared
    if lang == Lang::Python
        && params
            .first()
            .is_some_and(|p| p.name == "self" || p.name == "cls")
    {
        params.remove(0);
    }
    Some(Sig {
        name,
        parent: parent.map(str::to_string),
        generics: norm(&field_text(def, "type_parameters", src)),
        params,
        ret: norm(field_text(def, "return_type", src).trim_start_matches([':', '-', '>'])),
    })
}

fn params(list: Node, src: &[u8]) -> Vec<Param> {
    let mut out = Vec::new();
    let mut cur = list.walk();
    for p in list.named_children(&mut cur) {
        if matches!(
            p.kind(),
            "comment" | "line_comment" | "block_comment" | "attribute_item"
        ) {
            continue;
        }
        // Python's `typed_parameter` has no name field: its first child is the name
        let name_node = ["name", "pattern", "left"]
            .iter()
            .find_map(|f| p.child_by_field_name(f))
            .or_else(|| {
                (p.kind() == "typed_parameter")
                    .then(|| p.named_child(0))
                    .flatten()
            });
        let mut name = norm(text(name_node.unwrap_or(p), src));
        if p.kind() == "optional_parameter" {
            name.push('?');
        }
        out.push(Param {
            name,
            ty: norm(field_text(p, "type", src).trim_start_matches(':')),
            has_default: p
                .child_by_field_name("value")
                .or(p.child_by_field_name("right"))
                .is_some(),
        });
    }
    out
}

/// Collapse whitespace; keep a space only between two identifier characters, so `Dict[str, int]`
/// and `Dict[str,int]` read the same while `&mut self` stays `&mut self`.
fn norm(s: &str) -> String {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = String::new();
    let mut gap = false;
    for c in s.trim().chars() {
        if c.is_whitespace() {
            gap = true;
            continue;
        }
        if gap && out.chars().last().is_some_and(word) && word(c) {
            out.push(' ');
        }
        gap = false;
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use nox_protocol::Contract;

    fn contract(file: &str, name: &str, signature: &str) -> Contract {
        Contract {
            id: "C1".into(),
            kind: ContractKind::Function,
            owner: "c".into(),
            name: name.into(),
            file: file.into(),
            signature: signature.into(),
            behavior: String::new(),
            errors: vec![],
            request: None,
            response: None,
        }
    }

    fn verdict(file: &str, source: &str, name: &str, signature: &str) -> Verdict {
        // tests run on parallel threads: every call gets its own directory
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("nox-sig-{}-{n}", std::process::id()));
        std::fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
        std::fs::write(dir.join(file), source).unwrap();
        let v = check_signature(&contract(file, name, signature), &dir);
        let _ = std::fs::remove_dir_all(&dir);
        v
    }

    fn fails_with(v: Verdict, parts: &[&str]) {
        match v {
            Verdict::Fail(m) => {
                for p in parts {
                    assert!(m.contains(p), "`{m}` lacks `{p}`");
                }
            }
            other => panic!("expected a failure, got {other:?}"),
        }
    }

    #[test]
    fn python_matches_whatever_the_stub_body_or_spacing() {
        let src = "import x\n\n@deco\ndef hash_password(pw: str, rounds: int = 12) -> str:\n    raise NotImplementedError\n";
        for sig in [
            "hash_password(pw: str, rounds: int = 12) -> str",
            "def hash_password(pw:str,rounds:int=12)->str",
            "async def hash_password(pw: str, rounds: int = 12) -> str:",
        ] {
            assert_eq!(
                verdict("auth/hash.py", src, "hash_password", sig),
                Verdict::Pass,
                "{sig}"
            );
        }
    }

    #[test]
    fn python_reports_expected_and_actual() {
        let src = "def hash_password(password: str) -> str:\n    pass\n";
        fails_with(
            verdict(
                "h.py",
                src,
                "hash_password",
                "hash_password(pw: str) -> str",
            ),
            &[
                "expected: hash_password(pw: str) -> str",
                "actual: hash_password(password: str) -> str",
            ],
        );
    }

    #[test]
    fn python_catches_each_kind_of_drift() {
        let want = "f(a: int, b: str = 'x') -> bool";
        let cases = [
            ("def f(a: int, b: str = 'x') -> bool:\n    pass\n", true),
            ("def f(a: int, b: str) -> bool:\n    pass\n", false), // default dropped
            ("def f(b: str, a: int) -> bool:\n    pass\n", false), // order
            ("def f(a: float, b: str = 'x') -> bool:\n    pass\n", false), // type
            ("def f(a: int, b: str = 'x') -> None:\n    pass\n", false), // return
            ("def f(a: int, b: str = 'x'):\n    pass\n", false),   // return dropped
            (
                "def f(a: int, b: str = 'x', c: int = 0) -> bool:\n    pass\n",
                false,
            ), // extra
        ];
        for (src, ok) in cases {
            assert_eq!(
                verdict("m.py", src, "f", want) == Verdict::Pass,
                ok,
                "{src}"
            );
        }
    }

    #[test]
    fn python_receiver_is_not_compared() {
        let src = "class Repo:\n    def add(self, user: User) -> None:\n        pass\n    @classmethod\n    def make(cls, n: int) -> 'Repo':\n        pass\n";
        assert_eq!(
            verdict("r.py", src, "Repo.add", "add(user: User) -> None"),
            Verdict::Pass
        );
        assert_eq!(
            verdict("r.py", src, "Repo.make", "make(cls, n: int) -> 'Repo'"),
            Verdict::Pass
        );
        fails_with(
            verdict("r.py", src, "Repo.add", "add(user: Admin) -> None"),
            &["expected:"],
        );
    }

    #[test]
    fn python_generics_are_part_of_the_signature() {
        let src = "def first[T](items: list[T]) -> T:\n    raise NotImplementedError\n";
        assert_eq!(
            verdict("g.py", src, "first", "first[T](items: list[T]) -> T"),
            Verdict::Pass
        );
        fails_with(
            verdict("g.py", src, "first", "first(items: list[T]) -> T"),
            &["expected:"],
        );
    }

    #[test]
    fn python_methods_are_found_under_their_class() {
        let src = "class Repo:\n    def add(self, user: User) -> None:\n        pass\n\ndef add(x):\n    pass\n";
        assert_eq!(
            verdict("r.py", src, "Repo.add", "add(self, user: User) -> None"),
            Verdict::Pass
        );
        fails_with(
            verdict("r.py", src, "Repo.drop", "drop(self)"),
            &["not found"],
        );
        // the module-level `add` is not the method
        assert_eq!(verdict("r.py", src, "add", "add(x)"), Verdict::Pass);
    }

    #[test]
    fn rust_generics_self_and_return() {
        let src = "impl Repo {\n    pub fn put<T: Into<String>>(&mut self, key: T, n: usize) -> Result<(), Error> {\n        todo!()\n    }\n}\n";
        assert_eq!(
            verdict(
                "r.rs",
                src,
                "Repo::put",
                "pub fn put<T: Into<String>>(&mut self, key: T, n: usize) -> Result<(), Error>"
            ),
            Verdict::Pass
        );
        fails_with(
            verdict(
                "r.rs",
                src,
                "Repo::put",
                "fn put<T>(&mut self, key: T, n: usize) -> Result<(), Error>",
            ),
            &["expected:", "actual:"],
        );
        fails_with(
            verdict(
                "r.rs",
                src,
                "Repo::put",
                "fn put<T: Into<String>>(&self, key: T, n: usize) -> Result<(), Error>",
            ),
            &["&self"],
        );
    }

    #[test]
    fn rust_free_function() {
        let src = "pub fn parse(input: &str) -> Option<u32> {\n    unimplemented!()\n}\n";
        assert_eq!(
            verdict(
                "p.rs",
                src,
                "parse",
                "fn parse(input: &str) -> Option<u32>;"
            ),
            Verdict::Pass
        );
        fails_with(
            verdict("p.rs", src, "parse", "fn parse(input: &str) -> u32"),
            &["expected:"],
        );
    }

    #[test]
    fn typescript_function_arrow_and_method() {
        let src = "export function hashPassword(pw: string, rounds?: number): string {\n  throw new Error('x');\n}\nexport const verify = (pw: string, hash: string): boolean => false;\nclass Repo {\n  add(user: User): void {}\n}\n";
        assert_eq!(
            verdict(
                "a.ts",
                src,
                "hashPassword",
                "hashPassword(pw: string, rounds?: number): string"
            ),
            Verdict::Pass
        );
        assert_eq!(
            verdict(
                "a.ts",
                src,
                "verify",
                "function verify(pw: string, hash: string): boolean"
            ),
            Verdict::Pass
        );
        assert_eq!(
            verdict("a.ts", src, "Repo.add", "add(user: User): void"),
            Verdict::Pass
        );
        fails_with(
            verdict(
                "a.ts",
                src,
                "hashPassword",
                "hashPassword(pw: string): string",
            ),
            &["rounds?: number"],
        );
        fails_with(
            verdict(
                "a.ts",
                src,
                "verify",
                "verify(pw: string, hash: string): void",
            ),
            &["boolean"],
        );
    }

    #[test]
    fn javascript_defaults_and_untyped_params() {
        let src = "function add(a, b = 1) {\n  return a + b;\n}\nconst twice = x => x * 2;\n";
        assert_eq!(verdict("a.js", src, "add", "add(a, b = 1)"), Verdict::Pass);
        assert_eq!(verdict("a.js", src, "twice", "twice(x)"), Verdict::Pass);
        fails_with(verdict("a.js", src, "add", "add(a, b)"), &["expected:"]);
    }

    #[test]
    fn a_missing_symbol_or_file_fails() {
        fails_with(
            verdict("m.py", "x = 1\n", "f", "f()"),
            &["symbol `f` not found"],
        );
        let dir = std::env::temp_dir().join(format!("nox-sig-empty-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        fails_with(
            check_signature(&contract("nope.py", "f", "f()"), &dir),
            &["file `nope.py` not found"],
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_it_cannot_judge_is_skipped_never_passed() {
        assert!(matches!(
            verdict("m.go", "func f() {}", "f", "f()"),
            Verdict::Skipped(_)
        ));
        assert!(matches!(
            verdict("m.py", "def f(): pass", "f", "no parameter list here"),
            Verdict::Skipped(_)
        ));
        let mut c = contract("m.py", "User", "class User");
        c.kind = ContractKind::Class;
        assert!(matches!(
            check_signature(&c, Path::new(".")),
            Verdict::Skipped(_)
        ));
    }

    #[test]
    fn a_contract_file_cannot_leave_the_worktree() {
        let c = contract("../secret.py", "f", "f()");
        fails_with(
            check_signature(&c, Path::new(".")),
            &["leaves the worktree"],
        );
    }

    #[test]
    fn norm_keeps_words_apart_and_drops_other_gaps() {
        assert_eq!(norm("Dict[str,  int]"), "Dict[str,int]");
        assert_eq!(norm(" &mut   self "), "&mut self");
        assert_eq!(norm("a |  b"), "a|b");
    }
}
