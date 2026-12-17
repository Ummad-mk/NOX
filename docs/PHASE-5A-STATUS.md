# Phase 5-A status

Branch: `phase-5-a` (cut from `phase-4a`). Spec: [SPEC.md](SPEC.md) Phase 8 + related 2.11.3 / 2.14. Plan: 13 sub-phases, one commit each (`phase-5a.N: …`), push only when CI is green; finished sub-phases reach `main` through pull requests.

**As of 2026-12-13:** **5a.1–5a.10** (5a.8 half: check cache and `shared_env`; impacted checks wait for Phase 5) are merged into `main` (PR #5 for 5a.6, #27 for 5a.7, #32 for 5a.8, #33 for 5a.9, #34 for 5a.10). **5a.11a** (R3 + R5, PR #35) is merged; **5a.11b** (R4, PR #36) is merged; **5a.11c-1** (R6, replan) is built and in review; **5a.11c-2**, **5a.12** and **5a.13** are not started.

---

## Done (pushed)

| Commit | Summary |
|--------|---------|
| `phase-5a.1` | Generic X-agents catalog (agents / skills / commands), tolerant frontmatter, `subagents.lock` pinning + sync diff, `nox subagents` list/show |
| `phase-5a.2` | Skills from charters: install under backend dirs (opencode / `.claude`) or inject within `max_skills_tokens` |
| `phase-5a.3` | IDE-native subagents + provider toggle (`x-agents` / `ide` / `auto` / `off`), discovery table, `.nox/settings.toml`, `nox run --subagents`; shared integration worktree checkout fixed across runs |
| `phase-5a.4` | Planner-selectable `subagent` / `skills` on `TaskCard`, catalog in decompose prompt, scored role resolver, task-mode preamble |
| `phase-5a.5` | Resource ledger (local/cloud, RAM per grant), check-set RAM wait, idle guard + `waiting_for_ram`, I5 + P6; `NOX_FAKE_FREE_RAM_FILE` |
| `phase-5a.6` | Cloud capacity: rpm / tpm / daily token buckets, Retry-After backoff, circuit breaker, reroute via `SelectModel`, P11 |
| `phase-5a.7` | OOM lowers `dynamic_cap` by 1 (min 1) for the rest of the run, also after resume; adapter crash with OOM text and SIGKILLed checks classify as OOM; starvation guard also holds RAM across local endpoints; P7 + P8 |

Latest pushed tip: `phase-5a.6: cloud capacity (token buckets, Retry-After, circuit breaker, reroute), P11` (merged to `main` in PR #5).

### Also in place from earlier phases (used by 5-A)

- Parallel runtime loop, backends, merge queue, checkpoints / bisect / reset, ladder R0–R2 / R7, `nox-cli-agent`, scenario harness + log invariants + replay, P14 nightly stress.

---

## Remaining

### 5a.8 Merge throughput: impacted checks, check cache, shared caches

- **Open:** impacted post-rebase checks from `git diff` + overlapping merged tasks; full suite only if `post_merge_checks = "full"`. Needs the Phase 5 import graph (`nox-index`, still a stub); see DECISIONS.md
- **Done:** check-result cache `(tree hash, whole check)`; cache hits still emit `CheckFinished{pass}` for I1
- **Done:** shared build caches via `[verification] shared_env` (e.g. `CARGO_TARGET_DIR`)
- **Done:** tests for cache hits and misses, shared env and config. **Open:** selection tests (with the impacted part)

### 5a.9 Checkpoint / bisect robustness (S10)

- **Done:** a red checkpoint reruns what did not pass once (timeouts and spawn errors included, which `nox-verify` does not rerun); a pass on the rerun is `flaky` and the checkpoint is green. `flaky_rerun = 0` turns it off
- **Done:** every bisect probe uses the same rerun
- **Done:** bisect runs over the commits `0..=n` including the last green checkpoint; red already there → `BisectResult{None}`, pause, exit 4 (`needs_human`), nothing reset
- **Done:** tests: timeout at the checkpoint does not reset; timeout in a probe does not mislead bisect; `flaky_rerun = 0`; inconclusive exit 4; S10 with `max_parallel_agents = 1`

### 5a.10 Cross-agent consistency (8.10)

- **Done:** in-flight rule: a reader of a file another active task writes gets that file's contract signatures in the prompt ("Being rewritten by other tasks right now"), never the body
- **Done:** O3 `signature` checks for Python, Rust, JS, TS and TSX (tree-sitter, `nox-index`): functions and methods. They run in pre_merge, post_rebase and checkpoints; a mismatch is `CONTRACT_MISMATCH` and the retry prompt shows `expected: … / actual: …`. Other contract kinds and languages stay `skipped`
- **Done:** `allow_frozen`: a read/write overlap is exempt only on a stub from `design.stubs`; everything else still serializes (before, `allow_frozen` switched the rule off)
- **Done before:** manifests need `file:<name>` locks (P11 lint and planner auto-fix, Phase 3); 5a.10 adds the missing auto-fix test
- **Done:** tests: signature fails before merge and the retry sees both signatures; drift merged by another task fails after the rebase; reader of a frozen stub runs beside its writer with signatures only; a non-stub still serializes; `serialize` still serializes stubs
- **Open (Phase 5):** symbol index and repo map, class / data-model contracts, Java and C/C++

### 5a.11 Ladder R3 / R4 / R5 / R6 (S3)

Built in three parts, one PR each: **5a.11a** R3 + R5, **5a.11b** R4, **5a.11c** R6 (itself in two: replan without contract changes, then the contract change protocol).

- **Done (5a.11a):** R5: backends have `rank` and `default_level`; a task that keeps failing moves to the next higher rank that accepts its kind, with that backend's level, and routing keeps it at that rank or above. No stronger backend: the rung is skipped
- **Done (5a.11a):** R3: after a failure that showed missing context (`CONTEXT_MISSING`: the missing module is a project file) every later attempt gets a "Wider context" block: the files the failure names, the files its dependencies wrote, the interfaces it depends on and the ones its dependents rely on
- **Done (5a.11a, merged as PR #35):** until R4 and R6 exist the ladder skips them, so TASK_TOO_LARGE and repeated identical failures go to R5, or to `needs_human` when nothing is stronger
- **Done (5a.11a):** tests: three identical failures on the weak backend escalate to the strong one (R1, R2, R5); the same failures with one backend need a human; the routing floor; a missing module gets the wide context; the reducer and the pure ladder
- **Done (5a.11b, merged as PR #36):** R4: a task that needs a split (TASK_TOO_LARGE, a second TIMEOUT or OOM, three identical failures) is parked as `needs_human` with a split prompt in `.nox/prompts/R<run>-split-<task>-<n>.md`; the run goes on with the rest and ends with exit 4. The planner's reply (`{"children": [...]}`, ids `T7.1`, `T7.2`) goes in with `nox plan --reply <file>`, then `nox resume`
- **Done (5a.11b):** the reply is checked against split rules S1 to S6 (2 to 4 children, ids, write set inside the parent's and covering it, contracts from the parent, dependencies on siblings only) and the patched plan goes through the plan lint P1 to P11; an invalid reply gets a repair prompt like any planner reply
- **Done (5a.11b):** the parent becomes `superseded`; whatever depended on it or conflicted with it now refers to all its children; `max_split_depth` is read from the id (`T7.1.1` is depth 2), and at that depth R4 is skipped (R5, else a human)
- **Done (5a.11b):** tests: the pure split rules, the reducer, the reply parser and prompt, and scenarios with a canned reply (park, reply and resume with the dependent waiting for both children, invalid reply with repair, no JSON, retry)
- **Done (5a.11b2, fix):** a split no longer wipes the run's groups, and the children replace the parent in its group, so group integration checks still run after a split
- **Done (5a.11c-1):** R6 (replan, without contract changes): when a task cannot be split or moved to a stronger backend, or a checkpoint fails a second time with a new cause, the task is parked and new dispatch stops; attempts in flight finish, then the run ends with exit 4 and a replan prompt in `.nox/prompts/R<run>-replan-<n>.md` (failure report, the finished tasks, the cards to replace). The reply (`{"tasks": [...], "groups": [...]}`) goes in with `nox plan --reply <file>`, then `nox resume`
- **Done (5a.11c-1):** the reply replaces everything that is not finished: `done` tasks are frozen, the new tasks have new ids `T<n>`, depend only on frozen or new tasks, and are in exactly one group (rules R1 to R4); the plan they leave goes through the plan lint P1 to P11. A reply that carries `contracts`, `conventions` or `design` is refused (R5). `limits.max_replans_per_run` is the budget and only one replan is open at a time; `nox retry` / `nox abandon` on the task that asked cancels it
- **Done (5a.11c-1):** groups follow a replan: the reply's groups are added to the run's groups (a group keeps its integration checks), and replaced tasks leave their groups
- **Done (5a.11c-1):** tests: the pure replan rules and merge, the reducer (park, apply, cancel), the ladder (one at a time, budget), the prompt builder and reply parser, and scenarios with a canned reply (park and quiet run, reply and resume with the group check, invalid reply with repair and a refused contract change, retry, no budget, a second checkpoint failure)
- **Open (5a.11c-2):** the contract change protocol: approval of a contract diff, stubs regenerated, done tasks that implement or consume a changed contract back to pending (see the design notes in DECISIONS)
- **Open (Phase 7):** lessons in the wide context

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
| 5a.6 Cloud capacity + P11 | Done (merged, PR #5) |
| 5a.7 OOM / P7 / P8 | Done (merged, PR #27) |
| 5a.8 Impacted checks / cache | Cache + shared_env done; impacted open (needs Phase 5) |
| 5a.9 Checkpoint / bisect / S10 | Done (merged, PR #33) |
| 5a.10 In-flight / O3 / frozen | Done (merged, PR #34) |
| 5a.11 Ladder R3–R6 / S3 | R3 + R5 done (merged, PR #35); R4 done (merged, PR #36); R6 replan done (built, in review); contract change protocol remaining |
| 5a.12 Efficiency / bench | Remaining |
| 5a.13 Example / nightly / live / docs | Remaining |

---

## Notes

- Tests stay offline (mock adapter / fake scripts) except the optional live harness in 5a.13.
- CLI depends only on `nox-runtime` + `nox-protocol`; `nox-core` stays pure (no fs / process / wall clock).
- Grok Build and Antigravity IDE paths remain UNVERIFIED; live parallel run remains BLOCKED on credentials.
