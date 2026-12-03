# OPEN QUESTIONS

Unresolved items; safe defaults chosen meanwhile. Format: `- YYYY-MM-DD — question — safe default.`

- 2026-12-03 — License owner not specified; defaulted to MIT ("NOX contributors"). Owner to confirm or replace.
- 2026-12-03 — Typos in spec §1.1 ("writae toa `OPEN_QUESTIONS.md`"): file name `OPEN_QUESTIONS.md` used.
- 2026-12-03 — Phase 9/10 headings not visible in provided Part 3 text (ends at Phase 8); inferred Phase 9 = TUI, Phase 10 = benchmarks. Confirm against full spec; **re-paste tail + Appendix A** (referenced §A.1/A.3/A.4, `prompts/planner_*_v1.md`, `tests_repair`, mock-adapter scripting, `py-mini` §A.3) so `docs/SPEC.md` can be completed. `docs/SPEC.md` currently copies provided text verbatim + provenance note.
- 2026-12-03 — **F4** Ollama mechanics VERIFIED (v0.40.17, routes, `OLLAMA_NUM_PARALLEL`/`OLLAMA_MAX_LOADED_MODELS`, JSON-schema `format` in help) but functional generation on this 16 GB host **blocked by RAM** (real OOM output captured); `OLLAMA_NUM_PARALLEL`/`OLLAMA_MAX_LOADED_MODELS` effect not re-tested (service running). 
- 2026-12-03 — **F10** `clipboard` 0.5.0 name verified; **headless-Linux** behavior UNVERIFIED (Windows-only host); safe default = write prompt file only. 
- 2026-12-03 — **F7** Windows `taskkill /T /F` VERIFIED; **Linux/macOS kill-tree + resource-limits UNVERIFIED-BY-AGENT** (not accessible); intended methods recorded. 
- 2026-12-03 — **F8** `sysinfo` 0.40.5 Windows VERIFIED; Linux/macOS UNVERIFIED-BY-AGENT. 
- 2026-12-03 — **F9** measured on llama.cpp + 7.6B Q4_K_M; this host has ~16 GB total / ~4–8 GB free → **`min_free_ram_mb` default 2048 + `max_parallel_agents=1` matter**; numbers are this-machine measurements, not a universal guarantee. 
- 2026-12-03 — **F1** OpenCode on Windows = `.cmd` shim → spawn via `cmd /c`; `--format json` emits OpenCode event JSONL; local 7B output quality poor; **nothing bound to OpenCode** (no-lock-in). 
- 2026-12-03 — **F3** used the pre-existing 7.6B Q4_K_M GGUF blob, not a "small GGUF" (no small model present; not pulling). llama.cpp b12939 temp copy, not system-installed. 
- 2026-12-03 — **Java corpus**: no JUnit/Maven; `java` TEST_ASSERT captured as real `java.lang.AssertionError`; classifier JAVA rule targets JUnit `Tests run…Failures`/`AssertionFailedError` → Phase 2 must also match real `AssertionError` (rule data; corpus not hand-faked). 
- 2026-12-03 — **Ollama store**: `OLLAMA_MODELS=D:\ai\models` is set but model blob observed on **`C:\Users\Thinkbook\.ollama\models\blobs`**; `ollama list` still finds it. Pre-existing, not a session install. 
- 2026-12-3 — **kind** for task cards in my added provenance uses `implement`; spec §2.3.2 `kind ∈ implement|test|stub|config|refactor|docs`.
- 2026-12-03 — **LICENSE CONFLICT for push to `Ummad-mk/NOX`.** Remote `origin/main` has an **"Initial commit" (unrelated history)** adding **GNU AGPL-3.0** `LICENSE`. NOX spec §1.3 requires **"Only dependencies compatible with MIT/Apache-2.0 distribution"** + Phase-0 "**LICENSE (MIT or Apache-2.0; default MIT)**". My local committed **MIT** + `license="MIT"`. Three-way conflict. **RESOLVED by user: keep remote AGPL-3.0 + merge into `main` (allow-unrelated-histories); local MIT LICENSE dropped; Cargo `license=AGPL-3.0-only`.** 
  - **Spec conflict recorded:** conflicts with NOX Phase-0 explicit "LICENSE (MIT or Apache-2.0; default MIT)". NOX **§1.3 actual hard rule preserved**: "Only **dependencies** compatible with MIT/Apache-2.0 distribution"; my deps remain MIT/Apache-compatible.
- 2026-12-03 — **Phase 3 blocker honesty:** `prompts/planner_*_v1.md` are spec-named + reference **Appendix A** (not in provided document). Created minimal functional templates + embedded JSON Schema + noted NOT verbatim Appendix A; canned-reply Phase-3 flow works; **re-paste Appendix A** for exact prompts. Phase-3 mechanics (nox-exec::git, `nox-intel::planner` `ManualPaste`, `extract_json` §exact, repair, schemas) buildable WITHOUT model API.
