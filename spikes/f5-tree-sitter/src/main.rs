use tree_sitter::{Language, Parser};

fn parse(name: &str, lang: Language, src: &str) {
    let mut parser = Parser::new();
    parser.set_language(&lang).expect("set language");
    let tree = parser.parse(src, None).expect("parse");
    let root = tree.root_node();
    println!("{name}: root={} sexp={}", root.kind(), root.to_sexp().chars().take(60).collect::<String>());
    assert!(!root.has_error(), "{name} parse error");
}

fn main() {
    parse("python", tree_sitter_python::LANGUAGE.into(), "def f(a: int) -> int:\n    return a + 1\n");
    parse("rust", tree_sitter_rust::LANGUAGE.into(), "fn f(a: i32) -> i32 { a + 1 }\n");
    parse("javascript", tree_sitter_javascript::LANGUAGE.into(), "function f(a) { return a + 1; }\n");
    parse("typescript", tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(), "function f(a: number): number { return a + 1; }\n");
    parse("tsx", tree_sitter_typescript::LANGUAGE_TSX.into(), "const x = <div>hi</div>;\n");
    parse("java", tree_sitter_java::LANGUAGE.into(), "class C { int f(int a) { return a + 1; } }\n");
    parse("c", tree_sitter_c::LANGUAGE.into(), "int f(int a) { return a + 1; }\n");
    parse("cpp", tree_sitter_cpp::LANGUAGE.into(), "int f(int a) { return a + 1; }\n");
    println!("F5 OK: tree-sitter + 6 grammars parse");
}
