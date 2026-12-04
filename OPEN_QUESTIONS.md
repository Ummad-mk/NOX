# OPEN_QUESTIONS.md — unresolved items (stop conditions logged, safe default chosen)

Per NOX rule 8: on contradiction / external-tool drift / unmet DoD, write here and continue with the safe default. F-row resolution details are in `docs/FACTS.md`.

## Phase 0

- **License owner.** Spec: MIT or Apache-2.0, default MIT, "ask owner if not specified". No owner given → **MIT, copyright `(c) 2026 ummad`** (git global user). **Need owner confirmation.** 
- **Appendix A is missing from the pasted spec.** `docs/SPEC.md` references `Appendix A`, `Section A.3`, `A.4`, `planner_*_v1.md`, `executor_rules_v1.md`, `tests_repair`, `prompts/planner_*_v1.md`, `bench/calibration`, `bench/tasks`, `schemas/*.json` contents, `migrations/`, `nox.toml` commented defaults text, `adapters/` manifest format, `mock-adapter` scripting format (A.4). Not present in the user message; not invented. **Safe defaults:** Phase-0 `py-mini` = minimal real project (`DECISIONS.md`); planner prompt templates + schemas + corpus-validation details **deferred to Phase 3/4/5 where required**; need the real Appendix A text. 
- **`docs/SPEC.md` fidelity.** No source file on disk; reconstructed from the in-chat paste; can't verify byte-exactness; paste appears truncated before Appendix A. 
- **F3 provenance.** No standalone llama.cpp build (network blocked); F3 verified on `D:\Ollama\lib\ollama\llama-server.exe`. If NOX targets a machine without Ollama, need a real llama.cpp `llama-server` build. 
- **F10 `clipboard`.** crate not cached + network blocked + headless-Linux untestable → **UNAVAILABLE**; fallback write-prompt-file-only. 
- **Network.** crates.io API blocked; static.crates.io flaky; offline cache + `Cargo.lock` + `~/.cargo-vendor`. `ollama.com` cloud model unused. 
- **Windows PowerShell 5.1 quirks** captured in `windows-dev` lessons + `docs/FACTS.md`. 
- **`python3`** dead MS-Store alias on this box; `python` used. 
- **Git global `filter.lfs`** + `git-lfs` 3.7.1 present; harmless in a fresh repo without `.gitattributes`. 
- **MSVC vs MinGW.** C-compiler-for-C-corpus + bundled-SQLite uses MSVC; MinGW gcc lacks `as`/`ld`. 

## Phase 8 forward note (from spec, not Phase 0)
- `*.md` root-level-only glob decision for `globs_may_overlap`. (recorded; decide in Phase 8)
