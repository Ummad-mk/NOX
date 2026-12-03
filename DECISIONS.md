# DECISIONS

Every non-obvious choice, dated. Format: `- YYYY-MM-DD â€” question â€” choice â€” reason.`

- 2026-12-03 â€” Rust edition â€” **2021** (not 2024) â€” spec says stable 2021+; nox was scaffolded fresh with no legacy.
- 2026-12-03 â€” Toolchain pin â€” `rust-toolchain.toml` `channel = "1.100.1"` â€” exact installed stable; reproducible.
- 2026-12-03 â€” License â€” **MIT** â€” spec Phase 0 default when owner unspecified; owner confirmation noted in OPEN_QUESTIONS.md.
- 2026-12-03 â€” License year/copyright â€” "NOX contributors" 2026 â€” no owner name supplied.
- 2026-12-03 â€” Time library â€” pending; will record when first dependency is added (Phase 1), per spec "pick one".
- 2026-12-03 â€” `globs_may_overlap` root-level pattern rule (Phase 8 Â§8.2) â€” a pattern without `/` matches root-level only; `*.md` vs `docs/x.md` = false â€” spec itself flags this decision point.
- 2026-12-03 â€” Git-bash â€” CI scripts are POSIX `sh`; on this Windows machine run via `C:\Program Files\Git\bin\bash.exe`, not WSL `System32\bash.exe` â€” WSL has a separate filesystem/environment.
- 2026-12-03 â€” Windows Python for `pytest` â€” `pytest` (plain) resolves to Python 3.14.7 shim; Python 3.13 install has no `python.exe` and a broken `pytest.exe`; pytest 9.2.0 installed into Python 3.14.7. (Later uninstalled at user request; NOX does not require it.)
- 2026-12-03 â€” **No model/tool lock-in (user requirement)** â€” NOX must work with ANY model or tool, local OR cloud; user can pick any tool(s)/model(s). Already implied by spec Â§1.2/Â§2.8/Â§2.10/Â§2.14/Â§8.5: `executor.adapter` id + `adapter_cmd`, planner `manual|api|local`, `[[models.list]]` `kind=local|cloud`, OpenAI-compatible `endpoint`, mixed pools, protocol over JSON-RPC any-language adapters. NOTHING is hardcoded to OpenCode/Ollama/llama.cpp/qwen; Phase-0 probes (F1â€“F10) record facts in docs/FACTS.md only. UI (Phase 9 TUI / CLI) exposes selection; Phase 0 builds no logic.
- 2026-12-03 â€” Toolchain pin â€” `channel = "stable"` (stable = rustc 1.100.1 here) instead of exact `1.100.1`, to avoid re-adding a second toolchain copy after user-requested removal.

