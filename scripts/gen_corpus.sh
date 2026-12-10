#!/usr/bin/env bash
# Regenerate tests/corpus/<lang>/*.txt + *.expected.json with REAL tool outputs.
# Run under git-bash on Windows. Safe to re-run. Scratch goes to $SCRATCH.
set -uo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
CORPUS="$ROOT/tests/corpus"
SCRATCH="${SCRATCH:-${TMPDIR:-/tmp}/nox-corpus-scratch}"
NONEXISTENT=nox-nonexistent-program-xyz

mkdir -p "$CORPUS" "$SCRATCH"

cap() { # cap <outfile> <cmd...>
  local out="$1"; shift
  { "$@" ; } >"$out" 2>&1 || true
}

emit() { # emit <lang> <name> <class> <cmd...>
  local lang="$1" name="$2" class="$3"; shift 3
  local dir="$CORPUS/$lang"; mkdir -p "$dir"
  { "$@" ; } >"$dir/$name.txt" 2>&1 || true
  printf '{"class":"%s"}\n' "$class" >"$dir/$name.expected.json"
}

emit_missing_program() { # emit_missing_program <lang>
  local dir="$CORPUS/$1"; mkdir -p "$dir"
  bash -c "$NONEXISTENT --foo" >"$dir/missing_program.txt" 2>&1 || true
  printf '{"class":"ENV"}\n' >"$dir/missing_program.expected.json"
}

PY=python
if ! command -v "$PY" >/dev/null 2>&1; then PY=python3; fi

################################ PYTHON ################################
L=python; D="$SCRATCH/$L"; mkdir -p "$D"
printf 'def f(:\n    return 1\n' >"$D/syntax.py"
printf 'import nox_no_such_module_xyz\n' >"$D/import.py"
printf 'x = 1\nx + "a"\n' >"$D/type.py"
printf 'x = 1 + "a"\n' >"$D/type2.py"
printf 'def test_x():\n    assert 1 == 2\n' >"$D/test_failure.py"
printf 'def test_x():\n    assert False, "boom"\n' >"$D/test_failure2.py"
printf 'def f():\n    return 1\n' >"$D/syntax_ok_base.py"
printf 'x: int = "not an int"\n' >"$D/annotation.py"

emit "$L" syntax_error SYNTAX        "$PY" "$D/syntax.py"
emit "$L" missing_import IMPORT_MISSING "$PY" "$D/import.py"
emit "$L" type_error TYPE            "$PY" "$D/type.py"
emit "$L" type_error2 TYPE           "$PY" "$D/type2.py"
emit "$L" test_failure TEST_ASSERT   "$PY" -m pytest -q "$D/test_failure.py"
emit "$L" test_failure2 TEST_ASSERT  "$PY" -m pytest -q "$D/test_failure2.py"
emit "$L" test_failure_assert TEST_ASSERT "$PY" -m pytest -q "$D/test_failure.py"
emit_missing_program "$L"
emit "$L" syntax_tab SYNTAX "$PY" -c "$(printf 'x = 1\n\tbad indent')"
################################ RUST ##################################
L=rust; D="$SCRATCH/$L"; mkdir -p "$D"
printf 'fn main() { let x = ; }\n' >"$D/syntax.rs"
printf 'fn main() { println!("{}", undefined_var); }\n' >"$D/undefined.rs"
printf 'fn main() { let x: i32 = "s"; }\n' >"$D/type.rs"
printf 'use nox_no_such_crate::Thing;\nfn main() {}\n' >"$D/import.rs"
printf 'use std::no_such_module::X;\nfn main() {}\n' >"$D/import2.rs"
printf 'fn main() {}\n' >"$D/ok.rs"
printf '#[test]\nfn it_works() { assert_eq!(1, 2); }\n' >"$D/test_failure.rs"
printf '#[test]\nfn it_works() { assert!(false, "boom"); }\n' >"$D/test_failure2.rs"

emit "$L" syntax_error SYNTAX        rustc "$D/syntax.rs" -o "$D/syntax.bin"
emit "$L" type_error TYPE            rustc "$D/type.rs" -o "$D/type.bin"
emit "$L" undefined_name IMPORT_MISSING rustc "$D/undefined.rs" -o "$D/undefined.bin"
emit "$L" missing_import IMPORT_MISSING rustc "$D/import.rs" -o "$D/import.bin"
emit "$L" missing_import2 IMPORT_MISSING rustc "$D/import2.rs" -o "$D/import2.bin"
emit "$L" test_failure TEST_ASSERT   bash -c "rustc --test '$D/test_failure.rs' -o '$D/tf.exe' && '$D/tf.exe'"
emit "$L" test_failure2 TEST_ASSERT  bash -c "rustc --test '$D/test_failure2.rs' -o '$D/tf2.exe' && '$D/tf2.exe'"
emit_missing_program "$L"
################################ JAVASCRIPT/TS ########################
L=js; D="$SCRATCH/$L"; mkdir -p "$D"
printf 'function f( { return 1; }\n' >"$D/syntax.js"
printf 'require("nox_no_such_module_xyz");\n' >"$D/import.js"
printf 'const x = 1; x.foo.bar;\n' >"$D/type.js"
printf 'const x = null; x.foo;\n' >"$D/type2.js"
printf 'const assert = require("node:assert");\nassert.strictEqual(1, 2);\n' >"$D/test_failure.js"
printf 'import test from "node:test";\nimport assert from "node:assert";\ntest("x", () => { assert.strictEqual(1, 2); });\n' >"$D/nox_failure.test.js"
printf 'const x = 1;\nx();\n' >"$D/not_a_function.js"

emit "$L" syntax_error SYNTAX        node "$D/syntax.js"
emit "$L" missing_import IMPORT_MISSING node "$D/import.js"
emit "$L" type_error TYPE            node "$D/type.js"
emit "$L" type_error2 TYPE           node "$D/type2.js"
emit "$L" not_a_function TYPE        node "$D/not_a_function.js"
emit "$L" test_failure TEST_ASSERT   node "$D/test_failure.js"
emit "$L" test_failure2 TEST_ASSERT  bash -c "cd '$D' && node --test nox_failure.test.js"
emit_missing_program "$L"
################################ JAVA ##################################
L=java; D="$SCRATCH/$L"; mkdir -p "$D"
printf 'public class Syntax { void f( { }\n' >"$D/Syntax.java"
printf 'public class Import { NoxNoSuch.Class x; }\n' >"$D/Import.java"
printf 'public class T { public static void main(String[] a){ int x = "s"; } }\n' >"$D/Type.java"
printf 'public class T2 { public static void main(String[] a){ String s = null; int x = s; } }\n' >"$D/Type2.java"
printf 'public class TF { public static void main(String[] a){ if(1==2){} else { throw new AssertionError("boom"); } } }\n' >"$D/TF.java"
printf 'public class TF2 { public static void main(String[] a){ assert 1==2 : "boom"; } }\n' >"$D/TF2.java"

emit "$L" syntax_error SYNTAX        javac "$D/Syntax.java"
emit "$L" missing_import IMPORT_MISSING javac -d "$D" "$D/Import.java"
emit "$L" type_error TYPE            javac -d "$D" "$D/Type.java"
emit "$L" type_error2 TYPE           javac -d "$D" "$D/Type2.java"
emit "$L" test_failure TEST_ASSERT   bash -c "javac -d '$D' '$D/TF.java' && java -cp '$D' TF"
emit "$L" test_failure2 TEST_ASSERT  bash -c "javac -d '$D' '$D/TF2.java' && java -ea -cp '$D' TF2"
emit "$L" missing_import_pkg IMPORT_MISSING bash -c "javac -d '$D' '$D/Import.java'"
emit_missing_program "$L"
################################ C #####################################
L=c; D="$SCRATCH/$L"; mkdir -p "$D"
printf 'int main( { return 0; }\n' >"$D/syntax.c"
printf '#include <nox_no_such_header.h>\nint main(void){return 0;}\n' >"$D/import.c"
printf 'int main(void){ int x = (int*)0 + (int*)0; return x; }\n' >"$D/type.c"
printf '_Static_assert(1==2, "boom"); int main(void){ return 0; }\n' >"$D/test_failure.c"
printf 'int f(void); int main(void){ return f(); }\n' >"$D/undefined.c"

emit "$L" syntax_error SYNTAX        gcc -c "$D/syntax.c" -o "$D/syntax.o"
emit "$L" missing_import IMPORT_MISSING gcc -c "$D/import.c" -o "$D/import.o"
emit "$L" type_error TYPE            gcc -fsyntax-only "$D/type.c"
emit "$L" test_failure TEST_ASSERT   gcc -std=c11 -fsyntax-only "$D/test_failure.c"
emit "$L" undefined_reference IMPORT_MISSING gcc "$D/undefined.c" -o "$D/undef.exe"
printf 'int main(void){ return }\n' >"$D/syntax2.c"
printf 'int main(void){ int x = (int*)0 + (int*)0; return x; }\n' >"$D/type2.c"
emit "$L" syntax_error2 SYNTAX       gcc -c "$D/syntax2.c" -o "$D/syntax2.o"
emit "$L" type_error2 TYPE           gcc -fsyntax-only "$D/type2.c"
emit_missing_program "$L"
################################ CPP ###################################
L=cpp; D="$SCRATCH/$L"; mkdir -p "$D"
printf 'int main( { return 0; }\n' >"$D/syntax.cpp"
printf '#include <nox_no_such_header.hpp>\nint main(){return 0;}\n' >"$D/import.cpp"
printf 'int main(){ int x = "s"; return x; }\n' >"$D/type.cpp"
printf 'static_assert(1==2, "boom"); int main(){ return 0; }\n' >"$D/test_failure.cpp"
printf 'void f(); int main(){ f(); }\n' >"$D/undefined.cpp"

emit "$L" syntax_error SYNTAX        g++ -c "$D/syntax.cpp" -o "$D/syntax.o"
emit "$L" missing_import IMPORT_MISSING g++ -c "$D/import.cpp" -o "$D/import.o"
emit "$L" type_error TYPE            g++ -c "$D/type.cpp" -o "$D/type.o"
emit "$L" test_failure TEST_ASSERT   g++ -fsyntax-only "$D/test_failure.cpp"
emit "$L" undefined_reference IMPORT_MISSING g++ "$D/undefined.cpp" -o "$D/undef.exe"
printf 'int main(){ return }\n' >"$D/syntax2.cpp"
printf '#include <nox_no_such_header2.hpp>\nint main(){return 0;}\n' >"$D/import2.cpp"
emit "$L" syntax_error2 SYNTAX       g++ -c "$D/syntax2.cpp" -o "$D/syntax2.o"
emit "$L" missing_import2 IMPORT_MISSING g++ -c "$D/import2.cpp" -o "$D/import2.o"
emit_missing_program "$L"

echo "corpus written to $CORPUS"
