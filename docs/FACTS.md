# docs/FACTS.md — Verified ground truth (Phase 0)

Date of probes: **2026-12-03**. Host: **Windows 11, x86_64-pc-windows-msvc** (only OS available to this agent; see per-row notes).
"VERIFIED" = probe was actually run and real output pasted. "UNAVAILABLE" = tool not present / cannot run here. "UNVERIFIED-BY-AGENT" = method known, not proven on this machine. Nothing here is written from memory.

## Machine baseline (this host)
- Rust: `rustc 1.100.1 (20ddd0171 2026-11-25)`, `cargo 1.100.1`, toolchain `stable-x86_64-pc-windows-msvc`; `rustfmt`,`clippy` present. git `2.55.0.windows.3`. 
- RAM: `Win32_OperatingSystem` TotalVisibleMemorySize ≈ **15,902 MB**; free varies (measured ~3,039 MB at start, ~8,200 MB idle, ~4,200 MB with session apps). 
- Shells: PowerShell 5.1 + `C:\Program Files\Git\bin\bash.exe` (git-bash 5.3.15); **`C:\Windows\System32\bash.exe` is WSL — not used**. 
- Langs present: Python 3.14.7 (`C:\Users\Thinkbook\AppData\Local\Programs\Python\Python314`) + pytest 9.2.0 (installed); Node **v24.22.1**; Java **25.0.2**; **MinGW gcc/g++**; no `mvn`, no `mypy`, no `llama-server` on PATH initially.
- Ollama **0.40.17** `D:\Ollama\ollama.exe`, server `127.0.0.1:11434`, `OLLAMA_MODELS=D:\ai\models` (set) but **blobs observed on `C:\Users\Thinkbook\.ollama\models\blobs`**. Pre-existing models: `huihui_ai/qwen2.5-coder-abliterate:7b` (4.7 GB, GGUF **Q4_K_M**, ~7.6B params, `n_ctx_train` 32768; blob `sha256-3f77a775700ba9f211e46a69538e15ab9324609e02c7bd395a994c5d1c4139f6`) + `kimi-k3.1-pro:cloud`. 
- OpenCode **v2.4.4** (npm shim `C:\Users\Thinkbook\AppData\Roaming\npm\opencode.cmd`; spawning from a non-shell parent on Windows needs `cmd /c` — see windows notes; nothing here hardcodes it).
- llama.cpp **b12939** CPU x64 (`llama-b12939-bin-win-cpu-x64.zip`, 25,586,205 B from GitHub releases), binary **`llama-server.exe`**. Used a temp copy; **not** a system install.

---

## F1 — OpenCode non-interactive: **VERIFIED**
Probe: install OpenCode; `opencode --help`, `opencode run --help`, `opencode serve --help`, `opencode models`; trivial prompt in a scratch dir.
Version `opencode v2.4.4`. 

Command shape (real):
```
opencode run [flags] [<message...>]
  --model, -m provider/model#variant      # e.g. ollama/huihui_ai/qwen2.5-coder-abliterate:7b
  --format default|json                   # json = JSON-Lines events
  --agent, --title, --archived, --auto, --worktree/-w, --continue/-c, --session/-s, --fork, --file/-f
  (global) opencode <subcommand> [flags] [<directory>] ; --standalone | --server ; --print-logs ; --log-level
opencode serve [flags]  --hostname --port --cors --service --stdio   # "Start the v2 API and web server" = server mode
opencode models                          # lists provider/model ids (ollama/…, ollama/kimi-k3.1-pro:cloud, gemini-web/…, nvidia/…, github-copilot/…)
```
Run non-interactively against a directory = `cd <dir> && opencode run "<prompt>"` (directory arg on parent) or `opencode <dir> run …`. Model/provider = `-m provider/model`. 

Real trivial run (scratch git dir, `-m ollama/huihui_ai/qwen2.5-coder-abliterate:7b`, `--format json`, `cd` into temp dir):
```
opencode run "Reply with exactly one word: hello" -m ollama/huihui_ai/qwen2.5-coder-abliterate:7b --format json
```
Observed real JSON-Lines output + **exit status 0**:
```json
{"type":"step_start",…,"part":{"type":"step-start",…}}
{"type":"text",…,"part":{"type":"text","text":"<conversation-response>\n  <name>execute</name>\n  <arguments>\n    <code>\n      // Execute an error sweep on the self-improving-agent\n      const errors = tools.sweeper[\"error-sweep\"](\"self-improving-agent\");\n      return errors;\n    </code>\n  </arguments>\n</conversation-response>",…}}
{"type":"step_finish",…,"part":{"type":"step-finish","reason":"stop","tokens":{"input":2046,"output":71,"reasoning":0,"cache":{"read":4,"write":0}}}}
EXIT=0
```
**Caveats recorded (not NOX facts):** `--format json` emits OpenCode's own event JSONL, not the model's clean text; `step_finish` carries token counts + `reason`; the local 7B produced a hallucinated tool-call artifact instead of "hello" (model quality, not OpenCode mechanics). On Windows, `opencode` is a `.cmd` shim → spawn via `cmd /c`. `docs/FACTS.md` records facts; **nothing is bound to OpenCode** (see DECISIONS no-lock-in).

## F2 — rusqlite `bundled` + FTS5: **VERIFIED**
Probe: `cargo add rusqlite --features bundled`; `CREATE VIRTUAL TABLE t USING fts5(a);`. 
**rusqlite `0.43.0`** (`features=["bundled"]`), toolchain `x86_64-pc-windows-msvc`, MSVC C toolchain auto-located. Real run (`spikes/f2-fts5`, retained):
```rust
let c = rusqlite::Connection::open_in_memory().unwrap();
c.execute_batch("CREATE VIRTUAL TABLE t USING fts5(a);").unwrap();
c.execute("INSERT INTO t(a) VALUES ('hello world')", []).unwrap();
let n: i64 = c.query_row("SELECT count(*) FROM t WHERE t MATCH 'hello'", [], |r| r.get(0)).unwrap();
```
Output `fts5 match count = 1`, `EXIT=0`. **FTS5 available with `bundled`.** (Rebuild needs network once to re-populate cargo cache.)

## F3 — llama.cpp server: **VERIFIED** (b12939, CPU x64)
Probe: download llama.cpp b12939 `llama-b12939-bin-win-cpu-x64.zip`, run `llama-server`, `curl` each route.
Binary name **`llama-server`** (`.exe` on Windows). Real `llama-server --help` (779 lines, saved) — key real flags:
```
-c,    --ctx-size N            size of the prompt context (default: 0 = loaded from model)
-np,   --parallel N            number of server slots (default: -1, -1 = auto)
       --port PORT             (default: 9931)
       --host HOST
       --metrics               enable prometheus metrics endpoint (default disabled)
       --slots, --no-slots     expose slots monitoring endpoint (default: ENABLED; env LLAMA_ARG_ENDPOINT_SLOTS)
       --grammar GRAMMAR       BNF-like grammar constrain generation (+ --grammar-file)
-j,    --json-schema SCHEMA    JSON schema constrain generation (+ -jf/--json-schema-file)
```
Started (real): `llama-server.exe -m <GGUF> --host 127.0.0.1 --port 8090 -c 512 -np 1 --slots`. 
Routes (real responses; PowerShell needed `--data-binary @file` / `--%`, quotes are mangled in PS5.1 native args):
- **Health:** `GET /health` → `{"status":"ok"}`. 
- **OpenAI chat:** `POST /v1/chat/completions` → `{"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"Hello"}}],"usage":{"completion_tokens":2,"prompt_tokens":34,"total_tokens":36,"prompt_tokens_details":{"cached_tokens":0}},"system_fingerprint":"b12939-0df40737c","timings":{…}}`. `usage` present. 
- **Models:** `GET /v1/models` → `{"data":[{"id":"…","meta":{"vocab_type":2,"n_ctx":512,"n_ctx_train":32768,"n_embd":3584,"n_params":7615616512,"size":4677120000,"ftype":"Q4_K - Medium","format":"gguf"}}]}`. 
- **Per-slot info:** `GET /slots` → `[{"id":0,"n_ctx":512,"speculative":false,"is_processing":false}]`. Slot info route **exists**, enabled by `--slots` (default enabled); `/metrics` separate flag. 
- **Grammar constraint in request:** `"grammar":"root ::= \"hello\" | \"world\""` accepted → constrained output `"hello"`. 
- **JSON-schema constraint in request:** `"json_schema":{…}` accepted → `{"answer": …}` JSON object. (With server-level `--json-schema`/`-j`, and `response_format`, also supported per help.) 
- **Tokenize:** `POST /tokenize` `{"content":"hello world"}` → `{"tokens":[14990,1879]}`. Tokenize route **exists**. (`POST /detokenize` per help.) 
- **Context/slots split:** `effective_ctx = ctx-size / parallel` (spec §2.13); `-c` total context, `-np` slots. 
**Fallback recorded:** if per-slot info disabled → `slots_free = parallel_slots - in_flight` (per spec).

## F4 — Ollama: **VERIFIED (mechanics)** + **honest RAM limit on this host**
Probe: `ollama --help`, `ollama serve --help`, `ollama --version`, test `/api/generate`, `/api/chat`, `/v1/chat/completions`, `format`, `options.num_ctx`. 
**Ollama 0.40.17.** Server `OLLAMA_HOST` default `127.0.0.1:11434`. 

Real `ollama serve --help` environment (naming exactly as printed):
`OLLAMA_DEBUG`, `OLLAMA_HOST`, `OLLAMA_CONTEXT_LENGTH` (4k/32k/256k by VRAM), `OLLAMA_KEEP_ALIVE` (default "5m"), **`OLLAMA_MAX_LOADED_MODELS`** (max loaded models per GPU), `OLLAMA_MAX_TRANSFER_STREAMS`, `OLLAMA_MAX_QUEUE`, **`OLLAMA_NUM_PARALLEL`** (max parallel requests; 0=backend default), `OLLAMA_MODELS`, `OLLAMA_NO_CLOUD`, `OLLAMA_ORIGINS`, `OLLAMA_SCHED_SPREAD`, `OLLAMA_FLASH_ATTENTION`, `OLLAMA_KV_CACHE_TYPE` (f16), `OLLAMA_LOAD_TIMEOUT`, `LLAMA_ARG_*`. 
- **Parallel env vars (F4 asks): `OLLAMA_NUM_PARALLEL` + `OLLAMA_MAX_LOADED_MODELS`.** Names verified in help; **behavior not re-tested** on this box (service already running; can't restart without disturbing it) — marked mechanics-VERIFIED, effect UNVERIFIED-BY-AGENT. 
- **Routes:** native `POST /api/generate`, `POST /api/chat`, `GET /api/tags`, `GET /api/ps`, `POST /api/show`, `POST /api/embed`…; **OpenAI-compatible `POST /v1/chat/completions`, `POST /v1/completions`, `GET /v1/models`**; `GET /api/version`. 
- **JSON-schema output (F4 asks):** `format` accepts `"json"` or a **JSON Schema object** (per real help/observed); native `format:{…}` used. 
- **Honest request-test result on THIS 16 GB host:** real `POST /api/generate` against `huihui_ai/qwen2.5-coder-abliterate:7b` returned real **OOM**, not a fake success:
  ```json
  {"error":"llama-server process has terminated: exit status 1: ggml_backend_cpu_buffer_type_alloc_buffer: failed to allocate buffer of size 1555771392 … error loading model: unable to allocate CPU buffer"}
  {"error":"… CPU_REPACK buffer of size 3121348608 … unable to allocate CPU_REPACK buffer"}
  ```
  With ~4.2 GB free, Ollama's own `llama-server` can't allocate model + KV for a 7.6B Q4. **Same model + route + JSON-schema mechanics verified separately on raw llama.cpp (F3); on raw llama.cpp a real chat + schema + grammar succeeded at ~8 GB free.** F4 functional generation on Ollama is **blocked on RAM here**, recorded; F4 mechanics VERIFIED. (`num_ctx` smaller reduces KV.)
- **Contrast F3:** raw llama.cpp `llama-server` F3 succeeded at ~8 GB free; Ollama F4 here has ~4.2 GB free + its own runner. **min_free_ram_mb guard (spec) is real.**

## F5 — tree-sitter Rust crates + grammars: **VERIFIED**
Probe: `cargo search`; compile 10-line parse test per grammar.
**`tree-sitter = "0.27.2"`.** Real grammar crates + versions (cargo):
`tree-sitter-python 0.25.0`, `tree-sitter-rust 0.24.2`, `tree-sitter-javascript 0.25.0`, `tree-sitter-typescript 0.23.2`, `tree-sitter-java 0.23.5`, `tree-sitter-c 0.24.2`, `tree-sitter-cpp 0.23.4`. 
Load + parse compile test (real output; `spikes/f5-tree-sitter`):
```rust
let mut p = tree_sitter::Parser::new();
p.set_language(&tree_sitter::Language::new(tree_sitter_python::LANGUAGE)).unwrap();
let t = p.parse(src, None).unwrap();   // tree_sitter::Language::new(LANGUAGE)
```
**TypeScript uses `tree_sitter_typescript::LANGUAGE_TYPESCRIPT`** (and `LANGUAGE_TSX`); others `LANGUAGE`. Real output:
```
python: root=module error=false
rust: root=source_file error=false
javascript: root=program error=false
typescript: root=program error=false
java: root=program error=false
c: root=translation_unit error=false
cpp: root=translation_unit error=false
```
API `tree_sitter::Language::new(...)` confirmed for tree-sitter 0.27.2. (Parse errors in a file → `has_error`, never abort; spec Phase 5.)

## F6 — git worktree/rebase/ff behavior: **VERIFIED**
Probe: scratch repos, `git 2.55.0.windows.3`, real exit codes. (Default branch `master` unless `init -b main`.)
- `git worktree add -b <branch> <path> <ref>` → **0**; `git worktree add <path> <already-checked-out-branch>` → **128** ("already checked out"/"not match"); **one branch cannot be in two worktrees.** 
- `git worktree add <path> <branch>` (existing branch, not checked out) → 0. `git worktree add --detach <path> <commit>` (checkpoints) → 0. 
- `git rebase <onto>` conflict → **exit 1** (`CONFLICT (content)`, `error: could not apply`); rebase-in-progress marker under `git rev-parse --git-path rebase-merge`/`rebase-apply`; `git rebase --abort` → **0**. (`rebase <invalid-upstream>` → 128, not a conflict.) 
- `git merge --ff-only <branch>` fast-forwardable → **0**; not fast-forwardable → **128** `fatal: Not possible to fast-forward, aborting.` 
- `git worktree remove <path>` clean → 0; dirty → **128**; `git worktree remove --force <path>` → **0**; `git worktree prune` → 0; `git worktree list`. 
- `git reset --hard <commit>` inside a `.nox/worktrees` worktree (allowed there per spec §8.7/§2.12); never outside. 
**Matches spec §1.4 F6.** 

## F7 — process-tree termination: **VERIFIED on Windows and macOS**; Linux UNVERIFIED-BY-AGENT
Probe: spawn `cmd.exe /c …` with nested `start /b ping …` children (parent + child + grandchildren); kill; verify. 
**Windows real output** (`taskkill.exe /PID <pid> /T /F`):
```
parent pid=30920  direct children=4  ping_total=3
SUCCESS: The process with PID 22064 (child process of PID 30920) has been terminated.
SUCCESS: The process with PID 3296  (child process of PID 30920) has been terminated.
SUCCESS: The process with PID 34316 (child process of PID 30920) has been terminated.
SUCCESS: The process with PID 34064 (child process of PID 30920) has been terminated.
SUCCESS: The process with PID 30920 (child process of PID 27148) has been terminated.
ping_total_after=0  parent_alive=False
```
**Windows method (verified): `taskkill /PID <pid> /T /F`.** Rust `tokio::process` + Windows Job Objects (or `taskkill` shell-out) recommended for `nox-exec`. 
**macOS: VERIFIED (2026-12-08, Phase 3, macOS 27.2 arm64).** Method: spawn with `CommandExt::process_group(0)` (child leads its own group), kill with `kill -KILL -- -<pgid>` then `kill -KILL <pid>`. Probe `crates/nox-exec/tests/proc.rs::timeout_kills_grandchildren`: `sh -c 'sleep 30 & echo $!; sleep 30'` with a 500 ms timeout → parent and backgrounded grandchild both gone (`kill -0 <grandchild>` fails). 
**Linux: UNVERIFIED-BY-AGENT** (no Linux host); same code path (`process_group(0)` + negative-pgid kill) is POSIX and expected to behave identically; alternatives `prctl(PR_SET_PDEATHSIG)` or cgroup v2. 
**Resource limits per OS (F7 asks):** Windows Job Objects (`JOB_OBJECT_LIMIT_PROCESS_MEMORY`, `…ACTIVE_PROCESS`, `…KILL_ON_JOB_CLOSE`); Linux `setrlimit`(RLIMIT_AS/RLIMIT_NPROC/RLIMIT_CPU) + cgroup v2 `memory.max`/`pids.max`, network namespaces for net-deny; macOS `setrlimit` + sandbox-exec(7); **network denial best-effort per spec; where unsupported `nox doctor` WARNs + report says "network not isolated"** (spec §2.12). 

## F8 — read free system RAM from Rust: **VERIFIED on Windows**; others recorded
Probe: `cargo search sysinfo`; spike. **`sysinfo = "0.40.5"`.** Real:
```rust
let mut sys = sysinfo::System::new().expect("sysinfo");  // returns Result in 0.40.5
sys.refresh_memory();
sys.available_memory(); // bytes; == free_memory on Windows here
sys.total_memory();
```
Real output `sysinfo available_memory_mb=4580 free_memory_mb=4580 total_memory_mb=15901`, cross-checked `Win32_OperatingSystem.FreePhysicalMemory/1KB`. (0.40.5 `System::new() -> Result`.) 
**Windows** can also call `GlobalMemoryStatusEx`. **Linux** `/proc/meminfo` `MemAvailable`. **macOS** `sysctl hw.memsize` + `vm.page_free_count`/`host_statistics64`. Linux/macOS **UNVERIFIED-BY-AGENT** here; **`sysinfo` abstracts all three — chosen for NOX.**

## F9 — model RAM on target machine (7–8B Q4 @ 4k/8k ctx): **VERIFIED on this host**
Probe: real `llama-server` + **`huihui_ai/qwen2.5-coder-abliterate:7b`** (GGUF **Q4_K_M**, ~7.6B params, ~4.68 GB on disk; `n_ctx_train` 32768), CPU, `-np 1`, measure `Get-Process.WorkingSet64` + `PeakWorkingSet64` + free-RAM delta after warmup. 
| context `-c` | **RSS MB** | PeakRSS MB | freeRAM Δ MB | free after |
|---|---|---|---|---|
| **4096** | **7471.4** | 7471.4 | 7441.8 | ~703 MB |
| **8192** | **7696**   | 7696   | 7576.4 | ~597 MB |
Same measurement method both rows. **~7.3–7.5 GB RSS for one 7.6B Q4_K_M @4k; +~0.2 GB for @8k** on 16 GB. KV grows with ctx; **on this 16 GB box with ~4–8 GB free it's tight; `min_free_ram_mb` + `max_parallel_agents=1` defaults matter**; Ollama-as-wrapper needed ~8 GB free (see F4). 
**Seeds `ram_base_mb` / `ram_per_1k_ctx_mb`** (spec §2.14): base ≈ ~4.7 GB weights + ~2.4 GB runtime; per-1k-ctx KV ≈ ~50–60 MB for this model; **estimates, live `ResourceSample.free_ram_mb` is authority** (spec).

## F10 — `clipboard` crate on headless Linux: **VERIFIED name; headless-Linux behavior UNVERIFIED-BY-AGENT**; safe default recorded
Probe: `cargo search clipboard`. **`clipboard = "0.5.0"`.** Not testable on this **Windows-only** host; headless-Linux (no X11/Wayland) reliability not proven. 
**Safe default per spec §1.4 F10: write the manual-paste prompt FILE only; clipboard is best-effort convenience; never require it.** (Phase 3 `nox plan` prints path + instruction; no clipboard dependency in `nox-core`.) 

## F11 — macOS: concurrent spawns leak pipes into children: **VERIFIED (Phase 4a.4)**
macOS has no `pipe2`, so Rust std creates a child's stdio pipes with `pipe()` and sets `FD_CLOEXEC` afterwards. A process spawned by another thread in that window inherits the pipe ends. Observed in the parallel run: a mock adapter inherited the write end of `git worktree add`'s stdout, so that `git` call (`Command::output`, reads to EOF) blocked until the ~1.5 s adapter exited — the 4th of 4 parallel attempts started late in ~1 of 10 runs; 0 of 15 after the fix.
**Rule:** every child process is spawned through `nox_protocol::spawn::{spawn, output}` (one process-wide lock around `Command::spawn`); pipe-less helpers (`kill`) use `quiet_status`.

---

## F12 — macOS: restart right after `nox run` exits: **observed (Phase 4a.6)**
Right after a `nox run` dies via `std::process::exit` while worker threads are spawning children, an immediate restart can briefly (< 50 ms; `lsof` already shows no holder) find the `nox.db.lock` flock still held. `exec::open_writer` therefore retries for up to 2 s before reporting `STORE_LOCKED`.

## F13 — OpenCode through `nox-cli-agent`: **VERIFIED protocol path; success path BLOCKED (credentials)**
- 2026-12-08, OpenCode 2.2.5 (Homebrew, macOS). `nox-cli-agent --profile opencode` ran `opencode run --format json --auto "<prompt>"` in a scratch repo and answered the JSON-RPC exchange: `initialize` → capabilities; `run_task` → one `progress` notification (`error: This API key has expired…`) and JSON-RPC error `-32006` (`AGENT_ENV`), which NOX classifies as ENV / `needs_human`.
- Observed OpenCode events on this host: `step_start`, `error` (`error.type = provider.auth`, `error.message`). `text` / `tool_use` / `step_finish` are parsed but not yet observed live (see OPEN_QUESTIONS).

## F14 — Windows: canonical paths break `git worktree add`: **VERIFIED (2026-12-10)**
On Windows `std::fs::canonicalize` returns verbatim paths (`\\?\C:\...`). Git for Windows turns them into `//?/C:/...` and `git worktree add` fails with exit 128 ("could not create leading directories ... Invalid argument"). The CLI canonicalizes the project root, so every run on Windows failed at the integration worktree (76 of 188 tests). **Rule:** paths handed to git go through `nox_protocol::spawn::plain_path`, which drops the `\\?\` prefix from plain drive paths.

## Failure corpus (Phase 0 deliverable)
**Real tool outputs, not hand-written.** `scripts/gen_corpus.sh` (git-bash) regenerates. `tests/corpus/<lang>/<name>.txt` + `<name>.expected.json` (`{"class":…}`). 
- Languages: **python (9), rust (8), js (8), java (8), c (8), cpp (8)**. ≥8 each; covering **SYNTAX · missing import · TYPE · TEST_ASSERT · missing program (ENV)** + extras. 
- Tool versions as in Machine baseline; scratch under temp. 
- **Java note:** no JUnit/Maven on host; `java` test-failure captures **real `java.lang.AssertionError`** (`java -ea`, `throw new AssertionError`) rather than JUnit `Tests run…Failures`. Classifier TEST_ASSERT rule for Java targets JUnit output; Phase 2 must also match real `AssertionError` (recorded here; rule data, not hand-faked corpus). 
- **Windows note:** `missing_program` captured via real `bash -c "nox-nonexistent-program-xyz --foo"` shell error; in NOX, spawn-failure itself → `ENV`. 

## CI / scaffolding (Phase 0)
- `scripts/ci.sh`: `cargo fmt --check` → `cargo clippy --all-targets -- -D warnings` → `cargo test --workspace` → `scripts/check_deps.sh`. 
- `scripts/check_deps.sh`: rejects `tokio|reqwest|ureq|rusqlite|tracing-subscriber` in `nox-core`; `std::fs|std::process|std::net|SystemTime|Instant::now|rand::` in `nox-core/src`; per-crate upward-dep rejection per §1.6. Tested by bad fixtures. 
- `spikes/` `f2-fts5`, `f5-tree-sitter`, `f8-free-ram`, `scripts/gen_corpus.sh`. 
- **`cargo add`/`cargo search` used for versions (no version written from memory); `Cargo.lock` will be committed.** 
