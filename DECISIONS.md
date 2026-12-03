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


## Phase 1

**Dependencies added (all MIT/Apache-2.0-compatible; `cargo add` picked versions; Cargo.lock committed; nox-core adds NONE):**
- `nox-protocol`: `serde`, `schemars`.
- `nox-store`: `nox-protocol`, `rusqlite`(bundled; F2; sqlite public-domain + MIT), `serde`, `serde_json`, `thiserror`, `blake3`, `time`, `toml`.
- `nox-cli`: `nox-runtime`, `nox-protocol`, `clap`, `serde_json`, `ureq`.
- `nox-runtime`: `nox-core`, `nox-protocol`, `nox-store`, `sysinfo`, `ureq`.
- `nox-testkit`: `nox-core`, `nox-protocol`, `nox-store`, `time`.
Justifications: serde/schemars serialization + JSON-Schema-from-types; rusqlite SQLite(F2); thiserror stable codes; blake3 artifact hashing; time RFC3339; toml config; clap CLI; ureq minimal HTTP (no extra TLS); sysinfo free-RAM(F8); nox-* internal per Â§1.6.

**Choices (2026-12-03):**
- **`nox-core` dep only `nox-protocol`, no I/O; `pub use nox_protocol;`.** No reducer in Phase 1 (Phase 2).
- **Single writer:** one `rusqlite::Connection` + exclusive adjacent `<db>.lock` `File::try_lock`; second writer `STORE_LOCKED`; readers `SQLITE_OPEN_READ_ONLY`. `append` is one `BEGIN IMMEDIATE` txn (durable before any command); `flush()` `wal_checkpoint(FULL)`. WAL + `synchronous=NORMAL` + `foreign_keys=ON` + `busy_timeout=5000`. Events append-only; seq strictly increasing; unknown kinds -> `EventPayload::Unknown`.
- **Snapshots** keep last 5; `rebuild_projections` clears projection tables; full event replay rebuild = Phase 2.
- **Artifact store:** `.nox/artifacts/<h[0..2]>/<h[2..]>`; blake3; temp+rename (atomic; Windows rename-over-existing removed); idempotent; verify-on-read `ARTIFACT_CORRUPT`; `gc` LRU-unpinned (mtime proxy; DB-index LRU recorded; Phase 1 skeleton honest). `atomic_write` helper.
- **Migrations:** forward-only `migrations/NNNN_name.sql`, embedded `include_str!`, each in a txn; `schema_meta.schema_version`; `schema_meta` pre-created by migrate (not in SQL). Migration test v0->v1 + idempotent. FTS5 external-content `lessons_fts` + sync triggers (F2).
- **Config:** built-in `Default` < user `~/.config/nox/config.toml` < project `nox.toml` < `NOX_<SECTION>_<KEY>` env (scalars); `deny_unknown_fields` + manual unknown check naming key+file; ranges; `kind/adapter/mode/edit_format/...` enums; **nothing bound to a model/tool** (no-lock-in). `nox.toml` template embedded; `nox init` does not overwrite. **`LevelMode` custom serde** (`auto|1|2|3|4|5`). `[parallel].reroute_after_ticks` + `red_validation` (Phase 8/7 keys; harmless). NOTE spec Â§2.8 Phase-8 adds `[verification].red_validation=true`; I expose it under `[verification]` (and `[parallel]`); harmless in Phase 1. **Unknown-key checked per layer before merge.**
- **CLI:** `nox init|doctor|status`, `--project/--json/-v/--no-color`, exit codes Â§2.9; `nox status` shows "no run"; `nox doctor` PASS/WARN/FAIL (git, repo, `.nox` writable, **FTS5**, free RAMâ‰¥min, adapter binary WARN, endpoints 2s WARN Phase1); `nox run` stub `EX_TOOL_MISSING` (Phase 4). `.nox/` added to `.gitignore`. `ProjectInitialized`.
- **`nox status` cold start measured ~27 ms (Windows, release, `Measure-Command`, no shell); bash-wrapped ~104 ms incl. shell/cd overhead.** `nox.exe` **5.4 MB**. **Idle RAM <30 MB not precisely measured on Windows** (fast-exit process; `PeakWorkingSet64` returns 0); small static-ish binary; honest.

**Performance gates (measured this host, release; `scripts/perf.sh`, `#[ignore]` + `cargo test --release`):**
- 100,000 events in batches of 64: **append 0.851 s** (â‰¤5); **read back 0.097 s** (â‰¤2).
- **p99 single-event durable append 1.918 ms** (append+flush; â‰¤5).
- `nox status` cold ~27 ms (â‰¤50; honest Windows shell note above).

**Serde tag conflicts (recorded):** spec wants `#[serde(tag="kind")]` + `EdgeAdded.kind`/`LevelAdapted.kind`, impossible in serde. `EdgeAdded.kind`â†’`edge_kind`, `LevelAdapted.kind`â†’`task_kind`. **`Unknown` unit + `#[serde(other)]`, NOT `Unknown{raw}`** (raw capture would need custom Deserialize; reducer skips Unknown in Phase 1; recorded).

