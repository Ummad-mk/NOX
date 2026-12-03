fn check(name: &str, lang: tree_sitter::Language, src: &str) {
    let mut p = tree_sitter::Parser::new();
    p.set_language(&lang).expect("load grammar");
    let t = p.parse(src, None).unwrap();
    println!(
        "{name}: root={} error={}",
        t.root_node().kind(),
        t.root_node().has_error()
    );
}

fn main() {
    check(
        "python",
        tree_sitter::Language::new(tree_sitter_python::LANGUAGE),
        "def f():\n    return 1\n",
    );
    check(
        "rust",
        tree_sitter::Language::new(tree_sitter_rust::LANGUAGE),
        "fn f() -> i32 { 1 }\n",
    );
    check(
        "javascript",
        tree_sitter::Language::new(tree_sitter_javascript::LANGUAGE),
        "function f() { return 1; }\n",
    );
    check(
        "typescript",
        tree_sitter::Language::new(tree_sitter_typescript::LANGUAGE_TYPESCRIPT),
        "function f(): number { return 1; }\n",
    );
    check(
        "java",
        tree_sitter::Language::new(tree_sitter_java::LANGUAGE),
        "class A { int f() { return 1; } }\n",
    );
    check(
        "c",
        tree_sitter::Language::new(tree_sitter_c::LANGUAGE),
        "int f(void) { return 1; }\n",
    );
    check(
        "cpp",
        tree_sitter::Language::new(tree_sitter_cpp::LANGUAGE),
        "int f() { return 1; }\n",
    );
}
