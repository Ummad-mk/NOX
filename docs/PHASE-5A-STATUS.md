# Phase 5-A status

Branch: `phase-5-a` (cut from `phase-4a`). Spec: [SPEC.md](SPEC.md) Phase 8 + related 2.11.3 / 2.14. Plan: 13 sub-phases, one commit each (`phase-5a.N: …`), push only when CI is green. `main` is never touched.

**As of 2026-12-08:** **5a.1–5a.5** are committed and pushed. **5a.6** is implemented locally (uncommitted). **5a.7–5a.13** are not started.

---

## Done (pushed)

| Commit | Summary |
|--------|---------|
| `phase-5a.1` | Generic X-agents catalog (agents / skills / commands), tolerant frontmatter, `subagents.lock` pinning + sync diff, `nox subagents` list/show |
| `phase-5a.2` | Skills from charters: install under backend dirs (opencode / `.claude`) or inject within `max_skills_tokens` |
| `phase-5a.3` | IDE-native subagents + provider toggle (`x-agents` / `ide` / `auto` / `off`), discovery table, `.nox/settings.toml`, `nox run --subagents`; shared integration worktree checkout fixed across runs |
| `phase-5a.4` | Planner-selectable `subagent` / `skills` on `TaskCard`, catalog in decompose prompt, scored role resolver, task-mode preamble |
| `phase-5a.5` | Resource ledger (local/cloud, RAM per grant), check-set RAM wait, idle guard + `waiting_for_ram`, I5 + P6; `NOX_FAKE_FREE_RAM_FILE` |

Latest pushed tip: `phase-5a.5: resource ledger (local/cloud, RAM per grant), check RAM wait, I5 + P6`.

### Also in place from earlier phases (used by 5-A)

- Parallel runtime loop, backends, merge queue, checkpoints / bisect / reset, ladder R0–R2 / R7, `nox-cli-agent`, scenario harness + log invariants + replay, P14 nightly stress.

---

## In progress (local, not committed)

### 5a.6 Cloud capacity — **code present, CI/commit/push not finished**

Implemented on the working tree (not yet on `origin/phase-5-a`):

- Pure `nox_core::capacity`: rpm / tpm / daily buckets, backoff, circuit hold (log timestamps)
- `EndpointHealth` on state; reducer updates from grants, tokens, INFRA, backoff, circuit events
- Scheduler treats holds like saturation; reroute via `SelectModel`; I5 rejects grants while held
- Runtime: Retry-After → `BackoffScheduled`, circuit open/close, stall pause when every ready task is held
- `nox-cli-agent` parses Retry-After into `data.retry_after_s`
- Tests: capacity unit tests, P11 e2e, rpm bucket e2e, Retry-After e2e; schema regen for `AttemptFinished.tokens`

**Still needed for 5a.6:** run `scripts/ci.sh`, commit `phase-5a.6: …`, push `origin/phase-5-a`.

---

## Remaining

### 5a.7 OOM, dynamic cap, starvation (P7, P8)

- Detect OOM (SIGKILL + low RAM, OOM markers, sampler below floor) → classify OOM
- On OOM: `dynamic_cap = max(1, dynamic_cap − 1)`, event + notify, ladder retry
- Optional `cap_recover_after_merges` (default off)
- Tests: P7 starvation dispatch; P8 OOM lowers cap to 1

### 5a.8 Merge throughput: impacted checks, check cache, shared caches

- Impacted post-rebase checks from `git diff` + overlapping merged tasks; full suite only if `post_merge_checks = "full"`
- Check-result cache `(tree hash, check id, argv hash)`; cache hits still emit `CheckFinished{pass}` for I1
- Shared build caches via `[verification] shared_env` (e.g. `CARGO_TARGET_DIR`)
- Tests: selection, cache hits, invariants

### 5a.9 Checkpoint / bisect robustness (S10)

- Flaky checkpoint: one rerun of failed checks → treat as pass if green
- Bisect double-run when `flaky_rerun > 0` and disagreement
- Inconclusive bisect → `needs_human`, pause, report evidence
- Tests: flaky does not reset; inconclusive exit 4; S10 with `max_parallel_agents = 1`

### 5a.10 Cross-agent consistency (8.10)

- In-flight rule: readers of files being written get contract/stub signatures in the prompt
- O3 `signature` checks (Python / TS/JS / Rust) in pre_merge and post_rebase
- `allow_frozen` for stub read/write overlap
- Planner lint: manifests need `file:<name>` locks
- Tests: signature-only reader; signature fail before merge; frozen stubs concurrent

### 5a.11 Ladder R3 / R4 / R5 / R6 (S3)

- R3 wider context; R5 escalate by backend `rank`; R4 split / R6 replan via planner reply + contract approval
- Tests: S3 raise detail; R5 stronger backend; canned R4/R6 reply

### 5a.12 Efficiency engine + bench

- Worktree pool (reset under git mutex)
- Duration-aware critical-path weights from past attempts
- Optional `parallel.adaptive` cap
- `nox bench` → [parallel-results.md](parallel-results.md)
- Targets: ≥3.2× on 8 tasks / 4 slots; &lt;250 ms overhead; P14 seed &lt;45 s release

### 5a.13 Scenarios, worked example, nightly, live, docs

- `tests/e2e/parallel_example` (SPEC 8.11 T1–T6 + Variant B)
- S9 replay; S8 kill points in nightly; P2 overlap-lint coverage
- `nox calibrate --parallel N`; doctor warn on small `effective_ctx`
- `scripts/live_parallel.sh` (stays BLOCKED until credentials)
- Docs pass (DECISIONS, OPEN_QUESTIONS, FACTS, agents, parallel-results); final CI + push

---

## Checklist

| ID | Status |
|----|--------|
| 5a.1 Catalog / lock / list-show | Done (pushed) |
| 5a.2 Skills | Done (pushed) |
| 5a.3 IDE provider toggle | Done (pushed) |
| 5a.4 Planner subagent/skills | Done (pushed) |
| 5a.5 Resource ledger + P6 | Done (pushed) |
| 5a.6 Cloud capacity + P11 | Implemented locally — needs CI + commit + push |
| 5a.7 OOM / P7 / P8 | Remaining |
| 5a.8 Impacted checks / cache | Remaining |
| 5a.9 Checkpoint / bisect / S10 | Remaining |
| 5a.10 In-flight / O3 / frozen | Remaining |
| 5a.11 Ladder R3–R6 / S3 | Remaining |
| 5a.12 Efficiency / bench | Remaining |
| 5a.13 Example / nightly / live / docs | Remaining |

---

## Notes

- Tests stay offline (mock adapter / fake scripts) except the optional live harness in 5a.13.
- CLI depends only on `nox-runtime` + `nox-protocol`; `nox-core` stays pure (no fs / process / wall clock).
- Grok Build and Antigravity IDE paths remain UNVERIFIED; live parallel run remains BLOCKED on credentials.
