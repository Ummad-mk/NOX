# DECISIONS.md — dated log of non-obvious choices

Format: `- YYYY-MM-DD — question — choice — reason`. Anything unspecified in `docs/SPEC.md` picks the simplest conservative option and is recorded here. `docs/SPEC.md` is the only source of truth about NOX.

## Phase 0 (2026-12-04)

- 2026-12-04 — **Where the NOX repo lives.** — `C:\Users\Thinkbook\nox`, own `git init`, independent of the non-git parent `C:\Users\Thinkbook`. — Spec layout is `nox/`; parent isn't a git repo; NOX never touches a user's branch anyway.
- 2026-12-04 — **Brainstorming gate vs. explicit spec.** — User pasted the complete NOX v1.0 master spec ("read it"), then said "move forward" picking Phase 0; treat that as approval of the already-fully-specified Phase-0 scope; no further questions. — `brainstorming` skill; nothing is left open that would change what gets built.
- 2026-12-04 — **License.** — **MIT**, copyright `(c) 2026 ummad`. — Spec Phase 0: "MIT or Apache-2.0; default MIT"; no owner name given; git global user `ummad`. MIT satisfies "only MIT/Apache-2.0-compatible dependencies". See `OPEN_QUESTIONS.md`.
- 2026-12-04 — **`docs/SPEC.md`.** — Copy of the user-pasted master spec (read-only reference). — Spec §1.6. Caveat: exact byte-fidelity can't be verified (no source file was on disk; the paste appears to end at Phase 8; **Appendix A is not present**). Nothing was invented; absent parts noted in `OPEN_QUESTIONS.md`.
- 2026-12-04 — **Appendix A / `prompts/planner_*_v1.md` missing from paste.** — Not reconstructed; `prompts/` deferred to Phase 3 (where those templates are needed) and will be written then. — Rule 1: unspecified → don't invent. See `OPEN_QUESTIONS.md`.
- 2026-12-04 — **`tests/fixtures/py-mini` contents (spec §A.3 not present).** — Minimal real Python package: `pyproject.toml`, `mini/__init__.py`, `mini/core.py` (`add`,`greet`), `tests/test_core.py`; `python -m pytest` → 2 passed. — Rule 1: unspecified → simplest conservative choice. 
- 2026-12-04 — **Phase-0 skeleton dependency sets.** — All 11 crates empty compiling skeletons with **no** `[dependencies]` entries. — `cargo clippy --all-targets -D warnings` on this toolchain emits `cargo::unused_dependencies` warnings for declared-but-unused edges, which would fail CI; the `nox-core` depends-only-on-`nox-protocol`, `nox-store/nox-index/nox-exec/nox-verify/nox-intel→nox-protocol+nox-core`, `nox-runtime→all`, `nox-cli/nox-tui→nox-protocol+nox-runtime` order is **enforced** by `scripts/check_deps.sh` and restored in Phase 1 when crates actually use their dependencies. 
- 2026-12-04 — **`check_deps.sh` nox-testkit rule.** — `nox-testkit` may depend on protocol/core/store/exec/verify/intel/index/runtime; nothing in production may depend on it. — Spec lists nox-testkit but no order; conservative. Spikes are separate excluded packages, not checked.
- 2026-12-04 — **Rust edition.** — **2021.** — Spec "Rust stable toolchain, 2021+ edition"; conservative. 
- 2026-12-04 — **Toolchain pin.** — `rust-toolchain.toml channel = "stable"`. — Spec says pin; but this machine's only installed toolchain is `stable` = **1.100.1**, and pinning `channel="1.100.1"` makes rustup try `static.rust-lang.org` and **fail offline**. On a networked machine pin `channel="1.100.1"`. Measured `rustfmt 1.11.0`, `clippy 0.1.100`. 
- 2026-12-04 — **CI shell.** — `scripts/ci.sh` + `scripts/check_deps.sh` POSIX `sh`, no network; on Windows run via **Git-Bash `C:\Program Files\Git\bin\sh.exe scripts/ci.sh`** (`sh` not on PowerShell PATH). Scripts invoked as `sh scripts/...`. — Cross-platform spec + Windows reality; no `cargo add`/network in CI. 
- 2026-12-04 — **Cargo.lock.** — committed. — Spec rule 3. (`.gitignore` doesn't exclude it.)
- 2026-12-04 — **Cargo.lock + `cargo add`.** — crate versions come from `cargo add`/`cargo search`, **never memory**; on this offline machine `cargo add … --offline` against a pre-populated cache + `Cargo.lock`. — Spec rule 3. 
- 2026-12-04 — **Offline crate provisioning.** — crates.io API blocked; `static.crates.io` flaky; npm ok. Using cached `CARGO_HOME/registry/src`, `cargo add/run --offline`, committed `Cargo.lock`, and `~/.cargo-vendor` directory source-replacement (`{"files":{},"package":null}` `.cargo-checksum.json`, **no BOM**); targeted `[patch.crates-io]` for crates whose `.crate` can't be fetched (e.g. `libsqlite3-sys`). — Empirically required; `docs/FACTS.md`. 
- 2026-12-04 — **C compiler.** — MSVC **14.44.35230** + `link.exe` + Windows SDK + `vcvarsall.bat x64` (for `rusqlite bundled`, tree-sitter grammars, MSVC C/C++ assertions); **MinGW gcc 6.3.0 has `cc1` but no `as`/`ld`**, so gcc is used only with `-fsyntax-only`; `cl` not on PATH by default. — Measured. Rust target `x86_64-pc-windows-msvc`; `cc` auto-discovers VS. `clang`/`clang-cl` absent. 
- 2026-12-04 — **Python.** — `python` (3.14.7), **not `python3`** (dead MS-Store stub); pytest 9.2.0. py-mini test `python -m pytest`. NOX `verification.allowed_programs` includes both `python` and `python3`. 
- 2026-12-04 — **Time crate (spec §1.5 "pick one").** — `time` **0.3.55** (cached; RFC3339 UTC strings, `*_ms`/`*_s` units). Not wired into the Phase-0 skeleton. 
- 2026-12-04 — **HTTP client (spec §1.5 "choose minimal").** — defer to Phase 6; cached `ureq 3.5.2` (sync, minimal) vs `reqwest 0.13.5`. Not wired in Phase 0. 
- 2026-12-04 — **Reply/planner JSON extraction.** — conservative per spec §3.2 when implemented. (Not built in Phase 0.)
- 2026-12-04 — **F3 llama.cpp provenance.** — no separate llama.cpp download (network blocked); used **`D:\Ollama\lib\ollama\llama-server.exe`** (`llama-server`, llama.cpp-derived `b1-17701e48d`) — **F3 VERIFIED** on it. `llama-server` binary name + flags measured, not assumed. 
- 2026-12-04 — **F4 Ollama model store.** — global `OLLAMA_MODELS=D:\ai\models` (empty); real model at `~/.ollama/models`; server started with `OLLAMA_MODELS=C:\Users\Thinkbook\.ollama\models`; `ollama serve`. F4 VERIFIED on `huihui_ai/qwen2.5-coder-abliterate:7b`. 
- 2026-12-04 — **F9 model choice.** — `huihui_ai/qwen2.5-coder-abliterate:7b` Q4_K_M (7.62B, 4.36 GiB). Measured `ram_base_mb≈4758`, `ram_per_1k_ctx_mb≈54`, `n_ctx_slot`, KV 224/448 MiB @4k/8k. Tight RAM box; `min_free_ram_mb=2048` blocks parallel. 
- 2026-12-04 — **F10 clipboard fallback.** — `clipboard` crate unavailable + network blocked → **always write `.nox/prompts/<id>.md`; clipboard best-effort only.** F10 marked UNAVAILABLE. 
- 2026-12-04 — **F7 cross-OS.** — Windows `taskkill /T /F` + Job Objects **measured**; Linux `setsid`/`kill(-pgid)`/`PR_SET_PDEATHSIG`/`setrlimit`+cgroups + macOS `killpg`/`setrlimit` **UNVERIFIED-BY-AGENT** (no Linux/macOS access). 
- 2026-12-04 — **JS/TS TYPE for runtime `TypeError`.** — `javascript` corpus `type_error` = real `TypeError: x.foo is not a function`, expected `TYPE`, alongside `typescript` `error TS2322/TS2345`, `TS2307`. — Spec classifier JS/TS TYPE minimum `error TS\d+`; runtime `TypeError` added as `TYPE` in Phase 2 and documented. 
- 2026-12-04 — **Corpus output shape.** — `tests/corpus/<language>/<name>.txt` + `<name>.expected.json` `{"class":"<FAILURE_CLASS>"}`. Real outputs captured `cmd /c ... > file 2>&1`; not hand-written. 
- 2026-12-04 — **`.nox/` gitignore + `.opencode/`.** — `.nox/`, `target/`, `.opencode/`. 
- 2026-12-04 — **co-work claims.** — skipped for Phase 0 (brand-new standalone repo, single session). Will use `co-work` in-repo later. 

## Typo in source spec (recorded)
- The spec Phase-0 rule says "Stop and **writae toa** `OPEN_QUESTIONS.md`" — read as "write to". 
- `nox-core` rule says `std::time::SystemTime`/`Instant` usage forbidden; `check_deps.sh` greps `SystemTime` + `Instant::now`. (`std::time::Duration` is a pure value; allowed.)

## Phase 1
- 2026-12-04 � **serde kind tag vs payload kind field.** spec �2.6 says #[serde(tag="kind")] + EdgeAdded{...,kind,...} + LevelAdapted{...,kind,...}, which serde rejects (ariant field name 'kind' conflicts with internal tag). � **Rename payload fields edge_kind + 	ask_kind.** Conservative safe default; nothing else changed. Unknown{raw} fallback preserved. 
ox-protocol Event/EventPayload/Command, exact FailureClass/*Status/Check*/TaskKind/EditFormat/PlannerKind, #[allow(non_camel_case_types)] on FailureClass. schemars 1.2.3 generated schemas/design.schema.json + schemas/plan.schema.json committed + drift test. serde 1.0.229 / serde_json 1.0.154. � offline cached; 
ox/.cargo/config.toml vendor replacement **untracked**.

### Phase 1 performance gates (release, Windows 11 laptop, 16 GB)
- 2026-12-06 - **100k event append** 597 ms (gate 5 s) - batches of 500, WAL, one `flush()` at the end.
- 2026-12-06 - **100k event read-back** 168 ms (gate 2 s) - `events_since` pages of 1000.
- 2026-12-06 - **p99 durable single-event append** 3.03 ms (gate 5 ms), p50 1.73 ms - append + `flush()` (`wal_checkpoint(TRUNCATE)`); 500 samples after warm-up.
- 2026-12-06 - **`nox doctor` severity policy** - FAIL only for Phase-1 hard requirements (git missing, not a git repo, `.nox/` not writable, FTS5 unusable); WARN for advisory findings (free RAM below `min_free_ram_mb`, unreachable model endpoint, adapter not found). Spec 2.12 requirement 7 names only endpoints and adapter as WARN; RAM is WARN because the resource guard itself lands later. Recorded as the conservative default.