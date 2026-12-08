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



## Phase 2
- nox-core still depends ONLY on nox-protocol + non-I/O `regex`, `blake3`, `toml`, `serde`, `serde_json` (classifier regex; blake3 signatures; embedded `rules/classifier.toml`; serde state; serde_json grants). **No I/O crate; no std::fs/process/net/SystemTime/Instant::now/rand; no clock/RNG; `now` injected; `proptest` dev-only.** `check_deps.sh` nox-core allowed-list updated; nox-core `pub use nox_protocol`. 
- `step(state,event)->(State,Vec<Command>)` total+deterministic; unknown events skipped; invalid transitions -> `InvariantViolation`+paused (never silently ignored); no `panic!`. 
- `State` plain data; `RunStatus`/`TaskStatus`/`MergeQueueStatus` serde + `Default`. 
- **classifier `rules/classifier.toml`** data; `classify` ordered 1-11; IMPORT detail (CONTEXT_MISSING vs ENV-in-libraries vs IMPORT_MISSING); OOM; `not_implemented`. **Golden 100% on tests/corpus (49)**; corpus real outputs adjusted in Phase-2 where MY Phase-0 expectations were wrong per spec (C/C++ `undefined reference`->IMPORT_MISSING; rust `cannot find value`->IMPORT_MISSING; JS `TypeError`->TYPE (not just `error TS`); C real type via `invalid operands`; C/C++ `_Static_assert`/`static_assert` compile-time real on MinGW-no-as/ld; java real `AssertionError`). 
- **normalize §2.11.4 ordered**; **deviation: applies rule5/6 (timestamps/hex/duration) before rule4 `:\d+`** so timestamps survive to `<TS>`; same-error-different-path/line/ts => same strict sig; `<WT>`,`<PATH>`,`<ADDR>`,`<UUID>`,`<HASH>`,`<TS>`,`<DUR>`,`<STR>`,`<N>`; loose; excerpt cap 1200. **Pragmatic ordering; spec output preserved.** 
- `estimate_tokens=ceil(chars/3.5)`, usable `*0.85`, `effective_ctx`, `budget`, reserve 1500/3000, `drop_to_fit` order + NEVER_DROP. 
- **`globs_may_overlap` conservative**; `**`; root-only no-`/` rule recorded; **same-dir two-wildcards -> true (conservative over-serialize); `a/*` vs `a/b/c` true** (over-serialize acceptable per spec). `glob_match`. 
- `ladder::next` full R0-R7 + class starting rungs + skip-inapplicable + loop-detection(2 consecutive skip / 3 total ->R4/R5) + max_attempts_per_task->R7 + counted rules (INFRA/ENV/FLAKY not counted; conflict not counted by caller) + `max_attempts_run`. **ENV/INFRA/FLAKY not counted; their ladder termination handled externally (EnvFix/Backoff/Rerun); core property tested for counted classes.** 
- `schedule::tick` §8.3 full; `conflicts`; `critical_path_weight`; `SelectModel` then `DispatchTask`; no-dispatch-before-deps; RAM guard; all-or-nothing locks; active set; cap. **`serde_json::json!`.** 
- `merge::next_action` §8.6; pure over git facts; I1; conflict policy handled by caller; checkpoint. 
- **design::validate D1-D11**; **plan::lint P1-P11**; `LintError`. **P1 schema: typed `Plan` (serde) + committed `schemas/plan.schema.json`; `plan::lint` structural; full JSON-schema validation not re-embedded in nox-core.** P11 auto_fix_p11. 
- **`schema` already Phase-1.** 
- **Known simplifications recorded:** `rebuild_projections` (Phase1) + `schedule` `skipped_ticks`/`head_reservation`/`reroute` tracked but not fully persisted in `State` snapshot; `merge` `MergeAction`->commands mapping partial; `step` `CfgExt::config_approve_design`=true; `task_mut`. Phase-8 completes parallel details.

## Phase 3
- **Reducer drives planning.** `RunCreated`→`Designing`+`CallPlanner(Design)`; invalid `DesignReceived` stays `Designing` (repair rounds counted by the runtime from `*Received.lint_errors`, limit `planner.max_repair_rounds`, exceeded → `RunPaused` needs-human, exit 4); valid → `AwaitingDesignApproval`+`ShowForApproval`; `DesignRejected`→`Designing`+`CallPlanner(Design)`; `StubsCommitted`→`Decomposing`+`CallPlanner(Decompose)`. `CfgExt::config_approve_design` stub removed: approval policy lives in the runtime (`planner.approve_design=false` auto-emits `DesignApproved`).
- **Deterministic request ids** `R<run>-design-<n>` / `R<run>-decompose-<n>` derived from `RunState.design_requests`/`plan_requests` (`nox_core::step::next_request_id`), so a re-issued request after a crash overwrites the same prompt file instead of creating a new one. `DesignRequested`/`PlanRequested` gained optional `prompt_version` (template id, e.g. `planner_design_v1`); additive, `#[serde(default)]`, schema regenerated.
- **Provisioning split into two durable steps:** `provision_branch` (branch `nox/R<id>/integration` from user HEAD + worktree `.nox/worktrees/_integration`) → `IntegrationProvisioned`; `commit_scaffold` (stubs, tests, `docs/CONVENTIONS.md` if in layout; author `NOX <nox@localhost>`; message `nox: scaffold stubs and tests`) → `StubsCommitted`. Both idempotent (existing branch/worktree reused; HEAD already the scaffold commit → returned). Existing differing file at a scaffold path → `SCAFFOLD_CONFLICT` exit 3, never overwritten. User branch/working tree never touched (e2e-asserted byte-for-byte).
- **Crash recovery:** every command run re-derives pending work from the event log (`pending_commands`) — `nox plan --reply`, `nox approve` and `nox reject` first resume an interrupted provision / unissued request. Fault injection for tests: `NOX_FAULT_EXIT_AFTER=<EventKind>` exits 137 right after that event is durably appended.
- **Reply validation order:** `extract_json` → JSON Schema (`jsonschema` crate, schema from `schemars`, errors `SCHEMA` with instance path) → serde → `design::validate` / (`auto_fix_p11` + `plan::lint`). Lint warnings are reported, not rejected. Repair prompt `.nox/prompts/<request>-repair<n>.md` carries the error list and previous JSON.
- **Plan acceptance** is one atomic batch: `PlanReceived` + one `TaskCreated` per task (card JSON stored as artifact) + `PlanAccepted`; projections `runs`/`tasks`/`task_edges` written after. Known simplification: the in-memory reducer's `TaskCreated` does not yet carry deps/locks (card is in the artifact); Phase 4 loads cards when dispatching.
- **Dry-run table** omits the integration commit hash (only branch name) so output is deterministic and golden-testable (`tests/fixtures/phase3/dry_run.golden.txt`). Parallel-start set = greedy over ready tasks using `conflicts` (write-glob overlap + locks).
- **`exit` codes moved to `nox_runtime::exit`** so runtime reports carry their own code; CLI only prints.
- **F7 macOS:** children spawned in their own process group; kill = `kill -KILL -- -pgid` then pid (verified, see FACTS).
- **Repo hygiene:** `scripts/*.sh` made executable and BOMs stripped (shebang was unreadable); `py-mini` `__pycache__` untracked + ignored.

## Phase 4a — parallel-first execution (user instruction; spec conflict recorded)
- **Spec conflict:** spec Phase 4 is sequential and lists "Do NOT build: parallel dispatch". The user asked for parallel agent orchestration in this phase, so Phase 4a builds the Phase-8 core (tick with caps/slots/locks/grants, git mutex, serial merge queue with rebase + post-rebase checks, conflict policy, checkpoints/bisect/reset) on top of the Phase-4 deliverables. Still deferred: code index / impacted tests (Phase 5), static/learning router + calibration (Phases 6–7), best-of-N (Phase 7). `post_merge_checks` is always `full`.
- **4a.1 One adapter process per attempt.** Spawned with a filtered environment (`PATH HOME LANG USER TMPDIR TERM` + configured names) in its own process group; `initialize` → `run_task` → `shutdown`. A crash therefore affects only its own attempt (P10). Timeout, stall (no `progress` for `limits.stall_timeout_s`, only when the adapter advertises `streaming_progress`) and cancel all go `cancel` → grace → tree kill.
- **4a.1 Mock adapter script format** is NOX's own (Appendix A.4 not provided): `{log_file?, default?, tasks: {T: [step per attempt, last repeats]}}`, step keys `delay_ms progress write delete symlink status summary crash hang rpc_error`. `log_file` records start/end per call so tests can measure real concurrency.
- **4a.2 Git mutex** is a process-wide `std::sync::Mutex` (`nox_exec::git::git_lock`); NOX runs as one writer process per project, so no cross-process lock is needed. Held for worktree add/remove/prune, branch create/delete, rebase, ff-merge, reset; not for commits inside one worktree.
- **4a.2 Rebase uses `git rebase --onto <head> <base_commit>`**, replaying only the task's own commits. After an integration reset a task whose base contained the culprit merge would otherwise re-introduce it.
- **4a.2 Write-jail** covers both sides of renames and rejects added symlinks (mode 120000). A leftover worktree/branch with the same attempt name (crash) is removed and recreated; its contents were never trusted.
- **4a.2 nox-verify** kills timed-out checks by process group (same F7 method as `nox-exec::proc`); unused `nox-core` dependency removed.
- **4a.3 `TaskCreated` carries the full card** (`card`, `group_id`; additive, `serde(default)`, schema regenerated) so replay alone rebuilds deps/writes/locks — the reducer never reads artifacts. A `TaskCreated` without a card (Phase-3 logs) keeps its old behaviour.
- **4a.3 `step` no longer calls `tick`.** The runtime calls `schedule::tick_with(&state, now, &mut SchedMemo)` after each applied batch and turns each `DispatchTask` into one atomic batch `GrantIssued`(+`LockAcquired`)+`TaskDispatched`. `SchedMemo` (`skipped_ticks`, `head_reservation`) is volatile runtime memory, deliberately not in `State`: losing it on restart only delays the starvation guard by `starvation_ticks`, and keeping it out of `State` keeps replay identical (I9).
- **4a.3 Slots/grants in `State`.** Per-endpoint slot limits are `CoreConfig.endpoint_slots` (model/backend id → slots); a task occupies a slot while `granted` (from `GrantIssued` until `MergeQueued`/failure/`TaskReady`). Locks live in `TaskState.locks_held`; `LockAcquired` by a second holder is an `InvariantViolation`.
- **4a.3 Infra failures are free but bounded:** `max_infra_failures` (default 3) per task, then `needs_human` (otherwise an adapter that always crashes would loop forever, violating I6).
- **4a.3 Pure simulation** (`nox-core/tests/parallel.rs`, proptest 200 cases): random DAGs, caps 1–4, 1–2 endpoints with 1–2 slots, locks, random check/infra failures; asserts I2, I3, I4, I5, I7, I11 after every event and I6 + I9 (replay → identical commands and state) at the end.
