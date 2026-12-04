# FACTS.md — verified ground truth (NOX Phase 0)

Every external-tool fact NOX relies on lives here. Rule: until a fact is in this file it is **UNVERIFIED** and must not be built on. Each row: status, date, tool version, exact command run, real pasted output. Secrets redacted; no facts copied from memory.

**Date:** 2026-12-04 · **Agent OS:** Windows 11, PowerShell 5.1 + Git-Bash `sh`, `x86_64-pc-windows-msvc`
**Tool versions (measured):** rustc/cargo **1.100.1** (rustup `stable`), git **2.55.0.windows.3**, git-lfs **3.7.1**, MSVC **14.44.35230 / VS BuildTools 2022 17.14.45** + `cl 19.44.35230`, MinGW gcc **6.3.0** (no `as`/`ld`!), MSVC `cl` used for full C/C++ compiles, **Python 3.14.7** (`python`; `python3` is a dead MS-Store stub), pytest **9.2.0**, Node **24.22.1**, npm **11.19.1**, TypeScript **5.9.3** (nested under global `vercel`), Java/JDK **25.0.2**, **OpenCode v2.4.4**, **Ollama 0.40.17**, **llama-server** (llama.cpp-derived, build `b1-17701e48d`, Clang 18.1.8; shipped at `D:\Ollama\lib\ollama\llama-server.exe`).

**Model used:** `huihui_ai/qwen2.5-coder-abliterate:7b` — GGUF Q4_K_M, 7.62B params, ctx_train 32768, `n_embd` 3584, 28 layers, `n_head_kv` 4, chatml, ~4.68 GB blob. (This box has ~15.9 GB RAM total, ~2.5–6.6 GB free, no usable GPU; CPU inference.)

---

## F1 — OpenCode non-interactive invocation → **VERIFIED**

Command run (temp empty dir, real output, exit status read via `$LASTEXITCODE`):
```
opencode --version                                                   # opencode v2.4.4
opencode run --help                                                  # (real, key lines below)
opencode serve --help                                                # (real, key lines below)
opencode run --standalone --auto --model opencode/seaglass-alpha-free \
    "Reply with the single word OK"                                  # in a temp dir
```
Real `opencode run --help` key lines:
```
USAGE  opencode run [flags] [<message...>]
--model, -m string   Model to use in the format provider/model#variant
--agent string       Agent to use
--format choice      Output format (choices: default, json)
--file, -f string    File to attach to the message
--title string       Session title
--archived           Create the session archived so it stays out of session lists (useful for scripted or CI runs)
--auto               Auto-approve permissions that are not explicitly denied
--continue, -c / --session, -s string / --fork / --worktree, -w
GLOBAL FLAGS: --standalone | --server string | --print-logs | --log-level ...
```
Real `opencode serve --help`: `USAGE opencode serve [flags]`, `--hostname`, `--port`, `--cors`, `--service`, `--stdio`. Global `opencode serve` = "Start the v2 API and web server". Non-interactive is `opencode run`. Also top-level `--prompt`. `opencode models` lists `provider/model`. `opencode acp` = Agent Client Protocol server; `opencode api`.
Real run output + exit status:
```
> build · seaglass-alpha-free
OK
EXITCODE=0
```
**Conclusions for NOX (`adapters/opencode`, F1-driven):** non-interactive = `opencode run --standalone --auto --model <provider/model> --format json <prompt>` (and `[directory]` arg / `Set-Location`); model/provider selection `--model provider/model#variant`; **exit status is available** (`0` on success observed; `$LASTEXITCODE`, on Windows shims use `cmd /c opencode …`, npm `.cmd` shims need `cmd /c`); **server mode exists** = `opencode serve [--hostname --port --stdio]`. `opencode --version` = `opencode v2.4.4`. **Adapter `cancel`/process-tree kill must target `opencode.exe` + children (F7).** Note: OpenCode here itself is the harness; a nested `opencode run` works standalone. (`opencode run` output `format json` not exercised end-to-end with protocol parsing in Phase 0; Phase 4 builds `adapters/opencode` on this verified surface.)

## F2 — `rusqlite` + `bundled` includes FTS5 → **VERIFIED**

Crate **`rusqlite v0.43.0`**, feature **`bundled`** (also pulled `libsqlite3-sys v0.40.0`, `cc v1.12.0`, `find-msvc-tools v0.1.16`); **MSVC `cl.exe` 14.44.35230 auto-discovered** for bundled SQLite C. Version obtained via `cargo add rusqlite --features bundled`, not memory. Spike `nox/spikes/f2-fts5`. Real run:
```
$ cargo add rusqlite --features bundled            # Adding rusqlite v0.43.0; +bundled
$ cargo run
     Compiling libsqlite3-sys v0.40.0 ...
     Compiling rusqlite v0.43.0 ...
     Compiling f2-fts5 v0.1.0 ...
     Running `target\debug\f2-fts5.exe`
fts5 match count = 1
F2 OK: rusqlite bundled + FTS5 works
```
Program executed `CREATE VIRTUAL TABLE t USING fts5(a);`, `INSERT`, `SELECT count(*) FROM t WHERE t MATCH 'hello'` → `1`. **FTS5 available.** (Offline note: this machine has no crates.io API access; `.crate`s are fetched from `static.crates.io`, flaky IPv6 DNS; a pre-populated `CARGO_HOME/registry/src` + `~/.cargo-vendor` source-replacement dir + `cargo add/run --offline` is the working offline path. `cargo search` hitting `https://crates.io` times out; cached versions are pinned + `Cargo.lock` committed.)

## F3 — llama.cpp server → **VERIFIED**

**Binary name `llama-server`** (`D:\Ollama\lib\ollama\llama-server.exe`, llama.cpp-derived `b1-17701e48d`, also what Ollama spawns). Real `llama-server --help` key flags:
```
-m,    --model FNAME              model path to load
-c,    --ctx-size N               size of the prompt context (default: 0, 0 = loaded from model)   [env LLAMA_ARG_CTX_SIZE]
-np,   --parallel N               number of server slots (default: -1, -1 = auto)                  [env LLAMA_ARG_N_PARALLEL]
       --host HOST                listen address (default 127.0.0.1)
       --port PORT                port to listen (default: 9931)                                    [env LLAMA_ARG_PORT]
       --grammar GRAMMAR / --grammar-file FNAME      BNF-like (GBNF) grammar to constrain generations
-j,    --json-schema SCHEMA / -jf, --json-schema-file FILE   JSON schema to constrain generations (json-schema.org)
       --slots, --no-slots        expose slots monitoring endpoint (default: enabled)              [env LLAMA_ARG_ENDPOINT_SLOTS]
       --metrics / --props / --slot-save-path / --no-webui / --jinja / --chat-template ...
```
Started real server on the real GGUF:
```
llama-server.exe --model <gguf> --host 127.0.0.1 --port 8081 -c 4096 -np 1 --slots --offline
```
Real output: `srv load_model: initializing, n_slots = 1, n_ctx_slot = 4096`; `srv server_on_li: listening on http://127.0.0.1:8081`; `/health` first `{"error":{"message":"Loading model",...,"code":503}}` then **`{"status":"ok"}`**.
**OpenAI-compatible routes** (real, `POST /v1/chat/completions`, `GET /v1/models`): `/v1/chat/completions` → `{"choices":[{"message":{"role":"assistant","content":"OK"}},...],"usage":{...},"timings":{...}}`; `GET /v1/models` → `{"object":"list","data":[...,"meta":{"n_ctx":4096,"n_ctx_train":32768,"n_params":7615616512,"ftype":"Q4_K - Medium"}}],...}`. **Native routes:** `POST /completion` (needs `"prompt"`, returns `content`,`tokens_predicted`,`timings`; `"grammar"` + `"json_schema"` params; `/completion` `response_format`...), `POST /tokenize`, `POST /detokenize`, `GET /props`, `POST /props`, `GET /slots`, `GET /metrics`, `/health`, `/v1/chat/completions`, `/v1/completions`, `/v1/embeddings`, `/v1/models`, `/v1/responses`, `POST /completion`...
**Per-slot info route EXISTS:** `GET /slots` (enabled by `--slots`, default enabled; `endpoint_slots:true` in `/props`). Real `/slots` → `[{"id":0,"n_ctx":4096,"speculative":false,"is_processing":...,"n_prompt_tokens":...,"n_prompt_tokens_cache":...,"params":{...},"next_token":[...]}]`.
**Tokenize route EXISTS:** `POST /tokenize` `{"content":"hello world"}` → real `{"tokens":[14990,1879]}`.
**Grammar/JSON-schema constraint accepted** in requests (not only server flags): real `POST /completion {"grammar":"root ::= \"OK\""}` → `"content":"OK"`; real `POST /completion {"json_schema":{"type":"object","properties":{"name":{"type":"string"},"age":{"type":"integer"}},"required":["name","age"]}}` → `{"name":"Sam","age":30}`, schema **compiled to GBNF**; real `POST /v1/chat/completions {"response_format":{"type":"json_schema","json_schema":{...}}}` → schema-conforming JSON. **Use `usage` token counts; `timings`.** `model` field on responses = GGUF path unless `--alias`.
(Also `security: no API key is set and CORS allows all origins` warning; `--api-key` exists. NOX `local_only` should bind loopback.)

## F4 — Ollama → **VERIFIED**

**Ollama 0.40.17.** Real `ollama --help`: `serve create run stop pull push list ps cp rm ...`, `signin/signout`, `launch`. `ollama serve`. **Env vars (real server config dump):** `OLLAMA_NUM_PARALLEL` (`0`=auto), `OLLAMA_MAX_LOADED_MODELS` (`0`=auto), `OLLAMA_HOST` (`http://127.0.0.1:11434`), **`OLLAMA_MODELS`** (this box: `D:\ai\models` globally! server started with override `C:\Users\Thinkbook\.ollama\models`; actual model store used here `~/.ollama/models`), `OLLAMA_CONTEXT_LENGTH` (`0`), `OLLAMA_KEEP_ALIVE` (`5m`), `OLLAMA_LOAD_TIMEOUT`, `OLLAMA_MAX_QUEUE`, `OLLAMA_KV_CACHE_TYPE`, `OLLAMA_FLASH_ATTENTION`, `OLLAMA_VULKAN`, `OLLAMA_NO_CLOUD`, `OLLAMA_ORIGINS`. **No discrete GPU; CPU inference; ~15.5 GiB total ~2.5–6.6 GiB free.** `num_ctx` default **4096**.
**Native routes (real):** `GET /api/tags`, `POST /api/generate`, `POST /api/chat`, `POST /api/show`, `POST /api/pull`, `GET /api/ps`, `GET /api/version`, `/` health (`HEAD`). `/api/generate` real: `{"model":"huihui_ai/qwen2.5-coder-abliterate:7b","prompt":...,"stream":false,"options":{"num_ctx":4096,"num_predict":8}}` → `{"response":"OK","done":true,"done_reason":"stop","total_duration":...,"load_duration":...,"prompt_eval_count":25,"prompt_eval_duration":...,"eval_count":2,"eval_duration":...}`. `options.num_ctx` sets context; **model reloads when num_ctx changes** (`runner.num_ctx`, `n_ctx_slot`, `reloading model reason=runner options changed`).
**OpenAI-compatible (real):** `GET /v1/models`, `POST /v1/chat/completions`, `POST /v1/completions`, `POST /v1/embeddings`, `POST /v1/responses` at `http://127.0.0.1:11434/v1`; `usage` incl `prompt_tokens`,`completion_tokens`,`total_tokens`,`prompt_tokens_details.cached_tokens`; `stream`.
**JSON-schema output SUPPORTED:** native `/api/chat` `"format": <JSON-schema-object>` real → `{"name":"Sam","age":30}`; `"format":"json"`; OpenAI `/v1/chat/completions` `"response_format":{"type":"json_schema","json_schema":{...}}` real → schema-conforming JSON. (`kimi-k3.1-pro:cloud` requires ollama.com auth + network; local Qwen is what was verified.)
**Ollama runner IS llama-server:** spawns `D:\Ollama\lib\ollama\llama-server.exe --model <gguf> --port <n> --host 127.0.0.1 --no-webui --offline -c <num_ctx> -np 1 ...` (F3). 

## F5 — tree-sitter crates → **VERIFIED**

Crate **`tree-sitter v0.27.2`** + grammars **`tree-sitter-python v0.25.0`, `tree-sitter-rust v0.24.2`, `tree-sitter-javascript v0.25.0`, `tree-sitter-typescript v0.23.2`, `tree-sitter-java v0.23.5`, `tree-sitter-c v0.24.2`, `tree-sitter-cpp v0.23.4`** (+`tree-sitter-language v0.1.9`); names from `cargo add … --offline` + a real compile test, **not memory**. Grammars compile C (`cc` + MSVC `cl`). Spike `nox/spikes/f5-tree-sitter`. Real 10-line parse test output:
```
python: root=module ...
rust: root=source_file ...
javascript: root=program ...
typescript: root=program ...   (LANGUAGE_TYPESCRIPT)
tsx: root=program ...         (LANGUAGE_TSX)
java: root=program ...
c: root=translation_unit ...
cpp: root=translation_unit ...
F5 OK: tree-sitter + 6 grammars parse
```
Loading (`tree-sitter` 0.27.x): `let mut p = tree_sitter::Parser::new(); p.set_language(&tree_sitter_python::LANGUAGE.into())?; let tree = p.parse(src, None).unwrap();`; `tree_sitter::Language::from(...)`; grammar exports `LANGUAGE` (`LanguageFn`), `LANGUAGE_TYPESCRIPT`/`LANGUAGE_TSX`; `root.kind()`, `root.has_error()`, `root.to_sexp()`. Parse errors never abort; check `has_error()`. **C and C++ are separate grammars.** Python (this machine) and Rust are the Phase-5 minimum; others flagged experimental per spec.

## F6 — git worktree / rebase / ff-only → **VERIFIED** (git 2.55.0.windows.3)

Real scratch repo (`nox/spikes/f6-git/probe.ps1`); output + exit codes recorded:
```
git worktree add ../wt1 -b feat1                 EXIT=0   Preparing worktree (new branch 'feat1'); HEAD is now at <c> init
git worktree list                                EXIT=0
git worktree add ../wt2 feat1  (branch reuse)    EXIT=128 fatal: 'feat1' is already used by worktree at '.../wt1'   # one branch cannot be checked out in two worktrees
git rebase main   (conflict)                     EXIT=1   Auto-merging f.txt; CONFLICT (content): Merge conflict in f.txt; error: could not apply ...; Could not apply ...   # rebase conflict status = 1
git rebase --abort                               EXIT=0   # clean state restored
git status --porcelain (after abort)             EXIT=0   (empty)
git merge --ff-only feat1   (not fast-fwd)       EXIT=128 fatal: Not possible to fast-forward, aborting.
git worktree remove ../wt1   (dirty, no force)   EXIT=128 fatal: '../wt1' contains modified or untracked files, use --force to delete it
git worktree remove ../wt1 --force               EXIT=0
git worktree add ../wt-ghost -b ghost            EXIT=0
git worktree prune                               EXIT=0   # removes stale worktree registration after dir deleted
git worktree list                                (only main remains)
```
`git worktree add <path> -b <branch> [<commit>]`, `git worktree add <path> <existing-branch>`, `git worktree remove [--force]`, `git worktree prune`, `git worktree list`. **Conflict markers** `<<<<<<< / ======= / >>>>>>>`. Linear history = rebase + `merge --ff-only`. `git merge --ff-only` non-ff → 128. Worktree add on already-checked-out branch → 128. **Never two worktrees on one branch.** (`git worktree add --detach <path> <commit>` for detached; `git reset --hard` safe ONLY inside `.nox/worktrees`.)

## F7 — Process-tree termination per OS → **VERIFIED-WINDOWS**; Linux/macOS UNVERIFIED-BY-AGENT

**Windows (tested, `nox/spikes/f7-killtree/probe.ps1`):** spawn child `powershell` which spawns grandchild `powershell Start-Sleep 300`. Real:
```
child pid=32068  grandchild pid=30188
before kill: child_alive=True grand_alive=True
taskkill.exe /PID 32068 /T /F   → EXIT=0
   SUCCESS: ... PID 30188 (child process of PID 32068) has been terminated.
   SUCCESS: ... PID 32068 ... has been terminated.
after kill:  child_alive=False grand_alive=False
```
**Method (Windows): `taskkill /PID <pid> /T /F`** (kill whole tree + force); `Stop-Process -Force` does NOT recurse. **Resource limits (Windows): Job Objects** — `CreateJobObject`, `AssignProcessToJobObject`, `SetInformationJobObject(JOBOBJECT_EXTENDED_LIMIT_INFORMATION)`, `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, `JOB_OBJECT_LIMIT_PROCESS_MEMORY`, `JOB_OBJECT_LIMIT_ACTIVE_PROCESS`, CPU rate; `windows-sys`/`windows` crates (cached). Rust `std::process::Child::kill` kills only the direct child; for trees spawn under a Job Object / `CREATE_SUSPENDED`, or shell `taskkill`. 
**Linux (intended, UNVERIFIED-BY-AGENT on this Windows box):** `setsid` new session + `kill(-pgid, SIGKILL)` process-group kill; `kill` then recursive `pkill -P` / walk `/proc/<pid>/task/<tid>/children`; `PR_SET_PDEATHSIG`; `/proc/<pid>/status`. Resource limits: `setrlimit` (`RLIMIT_AS`,`RLIMIT_CPU`,`RLIMIT_NOFILE`,`RLIMIT_NPROC`,`RLIMIT_STACK`), cgroups v2 (`memory.max`,`pids.max`,`cpu.max`, `subtree_control`), `nix`/`libc`; network isolation `unshare -n`/network namespace; `seccomp`. Killing `kill -9 -<pgid>`. 
**macOS (intended, UNVERIFIED-BY-AGENT):** `setpgid` + `kill(-pgid, SIGKILL)`; `killpg`; no `/proc` (`sysctl kern.proc`, `proc_pidinfo`, `PROC_PIDTBSDINFO`); `pkill -P`. Resource limits `setrlimit`, `posix_spawnattr_set_...`, `sandbox-exec`; no cgroups. 
**Rust `tokio::process::Command` + `kill_on_drop(true)`** kills only the direct child; NOX needs its own kill-tree + startup `reconcile()` orphan sweep. (Windows `.cmd`/`.ps1` shims need `cmd /c`.)

## F8 — Free system RAM on each OS from Rust → **VERIFIED-WINDOWS**; Linux/macOS recorded

**Chosen crate `windows-sys` v0.101.0**, feature `Win32_System_SystemInformation`. Spike `nox/spikes/f8-ram`. Real:
```
GlobalMemoryStatusEx(MEMORYSTATUSEX { dwLength = size_of::<MEMORYSTATUSEX>() as u32, .. })
total_mb=15901 available_mb=6667 memory_load_pct=58
F8 OK: GlobalMemoryStatusEx reads free RAM
```
Windows: `Win32::System::SystemInformation::GlobalMemoryStatusEx`, fields `ullTotalPhys`,`ullAvailPhys`,`dwMemoryLoad`,`ullAvailPageFile`. (`sysinfo v0.40.5` cached but pulls `objc2-core-foundation` for macOS targets → not usable in an offline cache; `sysinfo` `System::refresh_memory()` + `available_memory()`/`free_memory()` is the cross-OS convenience if network present.) 
**Linux:** `sysinfo`, or read `/proc/meminfo` `MemAvailable:` (kB→MiB), `sysinfo(2)`, `procfs`. 
**macOS:** `sysinfo`, `sysctl hw.memsize`, `host_statistics64`/`vm_statistics64` (`vm_page_free_count`,`vm_page_inactive_count`), `host_page_size`. 
Units: NOX uses MiB. 

## F9 — Typical model RAM (7–8B Q4) at 4k / 8k ctx → **VERIFIED (measured, this machine; tight RAM)**

Real `llama-server` `huihui_ai/qwen2.5-coder-abliterate:7b` Q4_K_M, CPU-only, `-c <ctx> -np 1`, measured RSS of `llama-server.exe` process (and Ollama `llama-server`), plus llama.cpp's own `common_memory_breakdown`:
- **4k ctx (`-c 4096`): `llama-server` RSS ≈ 4758 MiB** (Ollama `ollama ps` SIZE **5.1 GB**; breakdown Host **1483.70 MiB** model + **224.00 MiB** KV + **150.02 MiB** compute + ~1857 total self; `CPU_REPACK` 2976.75 MiB buffer). KV cache **224.00 MiB** @4096 (K 112 + V 112, f16, 28 layers, `n_embd_k_gqa` 512). 
- **8k ctx (`-c 8192`, Ollama `num_ctx:8192`): `llama-server` RSS ≈ 4974 MiB**; `n_ctx_slot 8192`; KV **448 MiB** (@8192). 
- **model file 4.36 GiB (4683 MB), 4.91 BPW Q4_K_M**; `n_params 7,615,616,512`. 
- **Δ per 1k ctx ≈ +54 MiB RSS** (4k→8k +216 MiB). Seeds `ram_base_mb ≈ 4758`, `ram_per_1k_ctx_mb ≈ 54`. 
- **Machine RAM is tight:** total ~15.5 GiB, **free ~2.5–6.6 GiB**, swap ~3.3–7 GiB; model ~5 GB + KV leaves ~0.3 GB free at 8k on this box; **NOX `min_free_ram_mb` default 2048 will not allow `max_parallel_agents > 1` here**; load `num_ctx` carefully. (Spec target is a 16 GB laptop; this dev box is at/below it.) `ollama serve` CPU, `n_threads=10`, `OLLAMA_NUM_PARALLEL=0`, `default_num_ctx=4096`.
Measured `tokens_per_s` (CPU, real): ~5.6–7.4 gen, ~15–21 prompt (varies); NOX calibration will re-measure. 

## F10 — `clipboard` crate on headless Linux → **UNAVAILABLE / FAILED**

`cargo add clipboard --offline` → `error: the crate 'clipboard' could not be found in registry index`. Only cached crates can be used; `clipboard` is not vendored; **network to crates.io is blocked** in this environment; **headless-Linux reliability cannot be tested on this Windows box.** Per spec: **if unreliable, write the prompt file only.** NOX Phase-3 decision: **always write `.nox/prompts/<id>.md`; clipboard is best-effort optional convenience, never required.** (On Windows `windows-sys` clipboard APIs exist; not verified. Linux headless would need X11/Wayland `xclip`/`wl-copy` which aren't guaranteed.) `DECISIONS.md`. 

---

## Corpus (Phase-0 requirement 5) → committed
Real tool outputs (not hand-written) at `tests/corpus/<language>/<name>.txt` + sibling `<name>.expected.json` `{"class":"..."}`. Counts: `python` 8, `rust` 9, `java` 8, `javascript` 6, `typescript` 6, `c` 8, `cpp` 8 (≥8 required for Python+Rust; JS/TS + Java + C/C++ included since Node + JDK + MSVC + MinGW present). Coverage per language: syntax error, missing import, type error, failing assertion, missing program. Missing-program output real from Git-Bash `sh -c nonexistent-program-xyz` → `nonexistent-program-xyz: command not found`. C/C++: gcc `-fsyntax-only` (syntax/type/missing-header; **MinGW gcc has no `as`/`ld`** so full gcc links fail `CreateProcess`); **MSVC `cl` + `link` + `vcvarsall.bat x64`** for assertion/full compiles. Rust `rustc`/`cargo test`. TypeScript real `tsc 5.9.3`. Java `javac 25`, assertion real `java.lang.AssertionError` (`-ea`). 

## py-mini fixture → committed
`tests/fixtures/py-mini/`. Real `python -m pytest -q` → `2 passed in 0.02s`. **Section A.3 (exact py-mini contents) is not present in the user-pasted spec** (no Appendix A); minimal conservative project recorded in `DECISIONS.md`.

## Notes / honest limits
- **Network:** `crates.io` API `cargo search` **timed out**; `static.crates.io` `.crate` downloads **flaky (IPv6 DNS `fastly-static.crates.io`, `Could not resolve host`)**; **npm registry reachable**; Ollama registry (`ollama.com`) not used (local model). Working offline: pre-populated `CARGO_HOME/registry/src`, `cargo add/run --offline`, `Cargo.lock`, `~/.cargo-vendor` source replacement. `rustup` channel `stable` + `RUSTUP_OFFLINE=1` (pinning `1.100.1` triggers a `static.rust-lang.org` download → fails offline). 
- **Windows:** PowerShell **5.1**; `\n` is NOT a newline in PS strings (use backtick-`n); `Set-Content -Encoding utf8` writes **BOM** (use `[IO.File]::WriteAllText`); no `&&`; check `$LASTEXITCODE`; `cmd /c` for `.cmd` shims; `2>$null`; `pwsh` absent (`powershell`); `python3` is a dead MS-Store alias (`python`); `tsc` not on PATH; MSVC `cl`/`link` not on PATH (`vcvarsall.bat x64`); MinGW `as`/`ld` missing; `git` honors global `filter.lfs`; `OLLAMA_MODELS` global points to `D:\ai\models`. 
- **Only Linux/macOS-specific rows are marked UNVERIFIED-BY-AGENT**; Windows rows are measured.
