$ErrorActionPreference = 'Continue'
$nov = 'C:\Users\Thinkbook\nox'
$scratch = 'C:\Users\Thinkbook\AppData\Local\Temp\opencode\corpus'
$corpus = Join-Path $nov 'tests\corpus'
Remove-Item -Recurse -Force $scratch -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $scratch | Out-Null

$sh = 'C:\Program Files\Git\bin\sh.exe'

function emit($lang, $name, $class, $cmd) {
    $dir = Join-Path $corpus $lang
    New-Item -ItemType Directory -Force $dir | Out-Null
    $out = Join-Path $dir "$name.txt"
    & cmd.exe /c "$cmd > `"$out`" 2>&1"
    [System.IO.File]::WriteAllText((Join-Path $dir "$name.expected.json"), "{`n  `"class`": `"$class`"`n}`n")
    Write-Host "emitted $lang/$name"
}

# ---------------- Python ----------------
$p = Join-Path $scratch 'py'; New-Item -ItemType Directory -Force $p | Out-Null
[IO.File]::WriteAllText("$p\syntax.py", "def broken(:\n    pass\n")
[IO.File]::WriteAllText("$p\indent.py", "def f():\nreturn 1\n")
[IO.File]::WriteAllText("$p\modnotfound.py", "import nonexistent_pkg_xyz\n")
[IO.File]::WriteAllText("$p\importerror.py", "from os import nonexistent_thing_xyz\n")
[IO.File]::WriteAllText("$p\typeerror.py", "1 + 'x'\n")
[IO.File]::WriteAllText("$p\test_fail1.py", "def test_x():\n    assert 1 == 2\n")
[IO.File]::WriteAllText("$p\test_fail2.py", "def test_y():\n    assert 'a' == 'b', 'nope'\n")
emit 'python' 'syntax_error' 'SYNTAX' "python `"$p\syntax.py`""
emit 'python' 'indentation_error' 'SYNTAX' "python `"$p\indent.py`""
emit 'python' 'module_not_found' 'IMPORT_MISSING' "python `"$p\modnotfound.py`""
emit 'python' 'import_error' 'IMPORT_MISSING' "python `"$p\importerror.py`""
emit 'python' 'type_error' 'TYPE' "python `"$p\typeerror.py`""
emit 'python' 'pytest_assert_fail' 'TEST_ASSERT' "python -m pytest -q `"$p\test_fail1.py`""
emit 'python' 'pytest_assert_fail_msg' 'TEST_ASSERT' "python -m pytest -q `"$p\test_fail2.py`""
emit 'python' 'missing_program' 'ENV' "`"$sh`" -c `"nonexistent-program-xyz`""

# ---------------- Rust ----------------
$r = Join-Path $scratch 'rs'; New-Item -ItemType Directory -Force $r | Out-Null
[IO.File]::WriteAllText("$r\syntax1.rs", "fn main( { }\n")
[IO.File]::WriteAllText("$r\syntax2.rs", "fn main() { let x = ; }\n")
[IO.File]::WriteAllText("$r\e0432.rs", "use nonexistent_crate_xyz::foo;`nfn main() {}`n")
[IO.File]::WriteAllText("$r\e0433.rs", "fn main() { nonexistent_crate_xyz::foo(); }`n")
[IO.File]::WriteAllText("$r\e0308.rs", "fn main() { let x: i32 = `"s`"; }`n")
[IO.File]::WriteAllText("$r\e0425.rs", "fn main() { foo(); }`n")
[IO.File]::WriteAllText("$r\assert1.rs", "#[test] fn t() { assert!(1 == 2); }`n")
[IO.File]::WriteAllText("$r\assert2.rs", "#[test] fn t() { assert_eq!(1, 2); }`n")
emit 'rust' 'syntax_error' 'SYNTAX' "rustc `"$r\syntax1.rs`" -o `"$r\s1.exe`""
emit 'rust' 'syntax_error2' 'SYNTAX' "rustc `"$r\syntax2.rs`" -o `"$r\s2.exe`""
emit 'rust' 'e0432_unresolved_import' 'IMPORT_MISSING' "rustc `"$r\e0432.rs`" -o `"$r\e1.exe`""
emit 'rust' 'e0433_cant_find_crate' 'IMPORT_MISSING' "rustc `"$r\e0433.rs`" -o `"$r\e2.exe`""
emit 'rust' 'e0308_mismatched_types' 'TYPE' "rustc `"$r\e0308.rs`" -o `"$r\e3.exe`""
emit 'rust' 'e0425_cannot_find_value' 'IMPORT_MISSING' "rustc `"$r\e0425.rs`" -o `"$r\e4.exe`""
emit 'rust' 'test_failed' 'TEST_ASSERT' "rustc --test `"$r\assert1.rs`" -o `"$r\t1.exe`" `&`& `"$r\t1.exe`""
emit 'rust' 'assert_eq_failed' 'TEST_ASSERT' "rustc --test `"$r\assert2.rs`" -o `"$r\t2.exe`" `&`& `"$r\t2.exe`""
emit 'rust' 'missing_program' 'ENV' "`"$sh`" -c `"nonexistent-program-xyz`""

# ---------------- JavaScript (node) ----------------
$j = Join-Path $scratch 'js'; New-Item -ItemType Directory -Force $j | Out-Null
[IO.File]::WriteAllText("$j\syntax.js", "function broken( {`n")
[IO.File]::WriteAllText("$j\missing.js", "require('nonexistent_pkg_xyz');`n")
[IO.File]::WriteAllText("$j\typeerror.js", "const x = {}; x.foo();`n")
[IO.File]::WriteAllText("$j\assert.js", "const assert = require('node:assert'); assert.strictEqual(1, 2);`n")
[IO.File]::WriteAllText("$j\syntax2.js", "const x = ;`n")
emit 'javascript' 'syntax_error' 'SYNTAX' "node `"$j\syntax.js`""
emit 'javascript' 'syntax_error2' 'SYNTAX' "node `"$j\syntax2.js`""
emit 'javascript' 'cannot_find_module' 'IMPORT_MISSING' "node `"$j\missing.js`""
emit 'javascript' 'type_error' 'TYPE' "node `"$j\typeerror.js`""
emit 'javascript' 'assertion_failed' 'TEST_ASSERT' "node `"$j\assert.js`""
emit 'javascript' 'missing_program' 'ENV' "`"$sh`" -c `"nonexistent-program-xyz`""

# ---------------- TypeScript (tsc) ----------------
$ts = Join-Path $scratch 'ts'; New-Item -ItemType Directory -Force $ts | Out-Null
$tsc = 'node C:\Users\Thinkbook\AppData\Roaming\npm\node_modules\vercel\node_modules\typescript\bin\tsc'
[IO.File]::WriteAllText("$ts\syntax.ts", "function broken( {`n")
[IO.File]::WriteAllText("$ts\type.ts", "const x: number = 's';`n")
[IO.File]::WriteAllText("$ts\type2.ts", "function f(a: number): number { return a; }`nf('x');`n")
[IO.File]::WriteAllText("$ts\missing.ts", "import { x } from './nonexistent-module-xyz';`nconsole.log(x);`n")
[IO.File]::WriteAllText("$ts\syntax2.ts", "const x = ;`n")
emit 'typescript' 'syntax_error' 'SYNTAX' "$tsc `"$ts\syntax.ts`""
emit 'typescript' 'syntax_error2' 'SYNTAX' "$tsc `"$ts\syntax2.ts`""
emit 'typescript' 'ts2322_type_mismatch' 'TYPE' "$tsc `"$ts\type.ts`""
emit 'typescript' 'ts2345_arg_type' 'TYPE' "$tsc `"$ts\type2.ts`""
emit 'typescript' 'ts2307_missing_module' 'IMPORT_MISSING' "$tsc `"$ts\missing.ts`""
emit 'typescript' 'missing_program' 'ENV' "`"$sh`" -c `"nonexistent-program-xyz`""

# ---------------- Java ----------------
$jv = Join-Path $scratch 'java'; New-Item -ItemType Directory -Force $jv | Out-Null
[IO.File]::WriteAllText("$jv\Syntax.java", "public class Syntax { public static void main(String[] a) { int x = ; } }`n")
[IO.File]::WriteAllText("$jv\Illegal.java", "public class Illegal { public static void main(String[] a) { ; } }`n")
[IO.File]::WriteAllText("$jv\MissingPkg.java", "import com.nonexistent.pkg.X;`npublic class MissingPkg {}`n")
[IO.File]::WriteAllText("$jv\CannotFind.java", "public class CannotFind { public static void main(String[] a) { nonexistentMethod(); } }`n")
[IO.File]::WriteAllText("$jv\Type.java", "public class Type { public static void main(String[] a) { int x = `"s`"; } }`n")
[IO.File]::WriteAllText("$jv\Assertion.java", "public class Assertion { public static void main(String[] a) { assert 1 == 2 : `"nope`"; } }`n")
emit 'java' 'syntax_error' 'SYNTAX' "javac -d `"$jv`" `"$jv\Syntax.java`""
emit 'java' 'syntax_error2' 'SYNTAX' "javac -d `"$jv`" `"$jv\Illegal.java`""
emit 'java' 'package_does_not_exist' 'IMPORT_MISSING' "javac -d `"$jv`" `"$jv\MissingPkg.java`""
emit 'java' 'cannot_find_symbol' 'IMPORT_MISSING' "javac -d `"$jv`" `"$jv\CannotFind.java`""
emit 'java' 'incompatible_types' 'TYPE' "javac -d `"$jv`" `"$jv\Type.java`""
emit 'java' 'assertion_error' 'TEST_ASSERT' "javac -d `"$jv`" `"$jv\Assertion.java`" `&`& java -ea -cp `"$jv`" Assertion"
emit 'java' 'missing_program' 'ENV' "`"$sh`" -c `"nonexistent-program-xyz`""

# ---------------- C (gcc) ----------------
$c = Join-Path $scratch 'c'; New-Item -ItemType Directory -Force $c | Out-Null
[IO.File]::WriteAllText("$c\syntax.c", "int main( { return 0; }`n")
[IO.File]::WriteAllText("$c\missing_header.c", "#include <nonexistent_header_xyz.h>`nint main(void){return 0;}`n")
[IO.File]::WriteAllText("$c\undef_ref.c", "int missing(void);`nint main(void){ return missing(); }`n")
[IO.File]::WriteAllText("$c\type.c", "int main(void){ int x = `"s`"; return 0; }`n")
[IO.File]::WriteAllText("$c\assert.c", "#include <assert.h>`nint main(void){ assert(1==2); return 0; }`n")
[IO.File]::WriteAllText("$c\syntax2.c", "int main(void){ int x = ; return 0; }`n")
emit 'c' 'syntax_error' 'SYNTAX' "gcc `"$c\syntax.c`" -o `"$c\s.exe`""
emit 'c' 'syntax_error2' 'SYNTAX' "gcc `"$c\syntax2.c`" -o `"$c\s2.exe`""
emit 'c' 'missing_header' 'IMPORT_MISSING' "gcc `"$c\missing_header.c`" -o `"$c\m.exe`""
emit 'c' 'undefined_reference' 'IMPORT_MISSING' "gcc `"$c\undef_ref.c`" -o `"$c\u.exe`""
emit 'c' 'incompatible_types' 'TYPE' "gcc `"$c\type.c`" -o `"$c\t.exe`""
emit 'c' 'assertion_failed' 'TEST_ASSERT' "gcc `"$c\assert.c`" -o `"$c\a.exe`" `&`& `"$c\a.exe`""
emit 'c' 'missing_program' 'ENV' "`"$sh`" -c `"nonexistent-program-xyz`""

# ---------------- C++ (g++) ----------------
$cpp = Join-Path $scratch 'cpp'; New-Item -ItemType Directory -Force $cpp | Out-Null
[IO.File]::WriteAllText("$cpp\syntax.cpp", "int main( { return 0; }`n")
[IO.File]::WriteAllText("$cpp\conversion.cpp", "int main(){ int x = `"s`"; return 0; }`n")
[IO.File]::WriteAllText("$cpp\conv2.cpp", "void f(int){} `nint main(){ f(`"x`"); return 0; }`n")
[IO.File]::WriteAllText("$cpp\missing_header.cpp", "#include <nonexistent_header_xyz.hpp>`nint main(){return 0;}`n")
[IO.File]::WriteAllText("$cpp\assert.cpp", "#include <cassert>`nint main(){ assert(1==2); return 0; }`n")
[IO.File]::WriteAllText("$cpp\syntax2.cpp", "int main(){ int x = ; return 0; }`n")
emit 'cpp' 'syntax_error' 'SYNTAX' "g++ `"$cpp\syntax.cpp`" -o `"$cpp\s.exe`""
emit 'cpp' 'syntax_error2' 'SYNTAX' "g++ `"$cpp\syntax2.cpp`" -o `"$cpp\s2.exe`""
emit 'cpp' 'missing_header' 'IMPORT_MISSING' "g++ `"$cpp\missing_header.cpp`" -o `"$cpp\m.exe`""
emit 'cpp' 'invalid_conversion' 'TYPE' "g++ `"$cpp\conversion.cpp`" -o `"$cpp\c.exe`""
emit 'cpp' 'no_matching_function' 'TYPE' "g++ `"$cpp\conv2.cpp`" -o `"$cpp\c2.exe`""
emit 'cpp' 'assertion_failed' 'TEST_ASSERT' "g++ `"$cpp\assert.cpp`" -o `"$cpp\a.exe`" `&`& `"$cpp\a.exe`""
emit 'cpp' 'missing_program' 'ENV' "`"$sh`" -c `"nonexistent-program-xyz`""

Write-Host "corpus done"
