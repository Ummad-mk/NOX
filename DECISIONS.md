# DECISIONS

Every non-obvious choice, dated. Format: `- YYYY-MM-DD — question — choice — reason.`

- 2026-12-03 — Rust edition — **2021** (not 2024) — spec says stable 2021+; nox was scaffolded fresh with no legacy.
- 2026-12-03 — Toolchain pin — `rust-toolchain.toml` `channel = "1.100.1"` — exact installed stable; reproducible.
- 2026-12-03 — License — **MIT** — spec Phase 0 default when owner unspecified; owner confirmation noted in OPEN_QUESTIONS.md.
- 2026-12-03 — License year/copyright — "NOX contributors" 2026 — no owner name supplied.
- 2026-12-03 — Time library — pending; will record when first dependency is added (Phase 1), per spec "pick one".
- 2026-12-03 — `globs_may_overlap` root-level pattern rule (Phase 8 §8.2) — a pattern without `/` matches root-level only; `*.md` vs `docs/x.md` = false — spec itself flags this decision point.
- 2026-12-03 — Git-bash — CI scripts are POSIX `sh`; on this Windows machine run via `C:\Program Files\Git\bin\bash.exe`, not WSL `System32\bash.exe` — WSL has a separate filesystem/environment.
- 2026-12-03 — Windows Python for `pytest` — `pytest` (plain) resolves to Python 3.14.7 shim; Python 3.13 install has no `python.exe` and a broken `pytest.exe`; pytest 9.2.0 installed into Python 3.14.7. (Later uninstalled at user request; NOX does not require it.)
- 2026-12-03 — **No model/tool lock-in (user requirement)** — NOX must work with ANY model or tool, local OR cloud; user can pick any tool(s)/model(s). Already implied by spec §1.2/§2.8/§2.10/§2.14/§8.5: `executor.adapter` id + `adapter_cmd`, planner `manual|api|local`, `[[models.list]]` `kind=local|cloud`, OpenAI-compatible `endpoint`, mixed pools, protocol over JSON-RPC any-language adapters. NOTHING is hardcoded to OpenCode/Ollama/llama.cpp/qwen; Phase-0 probes (F1–F10) record facts in docs/FACTS.md only. UI (Phase 9 TUI / CLI) exposes selection; Phase 0 builds no logic.
- 2026-12-03 — Toolchain pin — `channel = "stable"` (stable = rustc 1.100.1 here) instead of exact `1.100.1`, to avoid re-adding a second toolchain copy after user-requested removal.
