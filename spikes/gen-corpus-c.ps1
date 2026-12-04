$ErrorActionPreference = 'Continue'
$scratch = 'C:\Users\Thinkbook\AppData\Local\Temp\opencode\corpus2'
$corpus = 'C:\Users\Thinkbook\nox\tests\corpus'
Remove-Item -Recurse -Force $scratch -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $scratch | Out-Null
$sh = 'C:\Program Files\Git\bin\sh.exe'
$vcvars = 'C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvarsall.bat'

function emit($lang, $name, $class, $cmd) {
    $dir = Join-Path $corpus $lang
    New-Item -ItemType Directory -Force $dir | Out-Null
    $out = Join-Path $dir "$name.txt"
    & cmd.exe /c "$cmd > `"$out`" 2>&1"
    [System.IO.File]::WriteAllText((Join-Path $dir "$name.expected.json"), "{`n  `"class`": `"$class`"`n}`n")
    Write-Host "emitted $lang/$name"
}

# clear old c/cpp
Remove-Item -Recurse -Force (Join-Path $corpus 'c') -ErrorAction SilentlyContinue
Remove-Item -Recurse -Force (Join-Path $corpus 'cpp') -ErrorAction SilentlyContinue

# ---------------- C ----------------
$c = Join-Path $scratch 'c'; New-Item -ItemType Directory -Force $c | Out-Null
[IO.File]::WriteAllText("$c\syntax.c", "int main( { return 0; }`n")
[IO.File]::WriteAllText("$c\syntax2.c", "int main(void){ int x = ; return 0; }`n")
[IO.File]::WriteAllText("$c\stray.c", "int main(void){ int x = @ 1; return 0; }`n")
[IO.File]::WriteAllText("$c\missing_header.c", "#include <nonexistent_header_xyz.h>`nint main(void){return 0;}`n")
[IO.File]::WriteAllText("$c\type.c", "int main(void){ int x = `"s`"; return 0; }`n")
[IO.File]::WriteAllText("$c\toomany.c", "void f(void){} `nint main(void){ f(1); return 0; }`n")
[IO.File]::WriteAllText("$c\assert.c", "#include <assert.h>`nint main(void){ assert(1==2); return 0; }`n")
emit 'c' 'syntax_error' 'SYNTAX' "gcc `"$c\syntax.c`" -fsyntax-only"
emit 'c' 'syntax_error2' 'SYNTAX' "gcc `"$c\syntax2.c`" -fsyntax-only"
emit 'c' 'stray' 'SYNTAX' "gcc `"$c\stray.c`" -fsyntax-only"
emit 'c' 'missing_header' 'IMPORT_MISSING' "gcc `"$c\missing_header.c`" -fsyntax-only"
emit 'c' 'incompatible_types' 'TYPE' "gcc `"$c\type.c`" -fsyntax-only"
emit 'c' 'too_many_arguments' 'TYPE' "gcc `"$c\toomany.c`" -fsyntax-only"
emit 'c' 'assertion_failed' 'TEST_ASSERT' "`"$vcvars`" x64 && cl `"$c\assert.c`" /Fe:`"$c\a.exe`" && `"$c\a.exe`""
emit 'c' 'missing_program' 'ENV' "`"$sh`" -c `"nonexistent-program-xyz`""

# ---------------- C++ ----------------
$cpp = Join-Path $scratch 'cpp'; New-Item -ItemType Directory -Force $cpp | Out-Null
[IO.File]::WriteAllText("$cpp\syntax.cpp", "int main( { return 0; }`n")
[IO.File]::WriteAllText("$cpp\syntax2.cpp", "int main(){ int x = ; return 0; }`n")
[IO.File]::WriteAllText("$cpp\missing_header.cpp", "#include <nonexistent_header_xyz.hpp>`nint main(){return 0;}`n")
[IO.File]::WriteAllText("$cpp\conversion.cpp", "int main(){ int x = `"s`"; return 0; }`n")
[IO.File]::WriteAllText("$cpp\conv2.cpp", "void f(int){} `nint main(){ f(`"x`"); return 0; }`n")
[IO.File]::WriteAllText("$cpp\conv3.cpp", "void f(){} `nint main(){ f(1); return 0; }`n")
[IO.File]::WriteAllText("$cpp\assert.cpp", "#include <cassert>`nint main(){ assert(1==2); return 0; }`n")
emit 'cpp' 'syntax_error' 'SYNTAX' "g++ `"$cpp\syntax.cpp`" -fsyntax-only"
emit 'cpp' 'syntax_error2' 'SYNTAX' "g++ `"$cpp\syntax2.cpp`" -fsyntax-only"
emit 'cpp' 'missing_header' 'IMPORT_MISSING' "g++ `"$cpp\missing_header.cpp`" -fsyntax-only"
emit 'cpp' 'invalid_conversion' 'TYPE' "g++ `"$cpp\conversion.cpp`" -fsyntax-only"
emit 'cpp' 'no_matching_function' 'TYPE' "g++ `"$cpp\conv2.cpp`" -fsyntax-only"
emit 'cpp' 'too_many_arguments' 'TYPE' "g++ `"$cpp\conv3.cpp`" -fsyntax-only"
emit 'cpp' 'assertion_failed' 'TEST_ASSERT' "`"$vcvars`" x64 && cl `"$cpp\assert.cpp`" /Fe:`"$cpp\a.exe`" && `"$cpp\a.exe`""
emit 'cpp' 'missing_program' 'ENV' "`"$sh`" -c `"nonexistent-program-xyz`""
Write-Host done
