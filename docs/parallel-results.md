# Parallel orchestration results (Phase 4a)

Measured on the development machine (macOS, Apple Silicon, 16 GB) with the mock adapter unless
stated otherwise. All numbers are from this machine; they are not a general guarantee.

## Speedup (P1)

4 independent tasks, each agent call takes 1.5 s, debug build:

| `max_parallel_agents` | wall clock | max concurrent agents |
|---|---|---|
| 1 | 7.17 s | 1 |
| 2 | 3.90 s | 2 |

Speedup **1.84×** (threshold 1.7×, asserted by `scenarios::p01_parallel_speedup_and_same_tree_as_sequential`).
The final integration tree is identical to the sequential run's tree. The overhead per task is
about 0.3 s: worktree, checks, commit, and the serial merge.

## Stress (P14)

200 tasks, 4 slots, seeded random dependency edges (30 % one edge, 10 % a second), 5 % of tasks
take the shared lock `file:package.json`, 8 % of tasks have a first attempt with no change and 4 % a
first attempt whose adapter crashes. Release build:

| seed | wall clock | result |
|---|---|---|
| 1 | 63.2 s | all 200 done; all invariants hold; no leaked worktrees or branches; no git lock errors |
| 2 | 62.1 s | same |
| 3 | 63.7 s | same |

`scripts/nightly.sh` runs 50 seeds (`NOX_STRESS_SEEDS`, `NOX_STRESS_TASKS`, `NOX_STRESS_FIRST_SEED`).
It is not part of per-commit CI.

## Real agents

**Not yet run (BLOCKED by credentials).** OpenCode 2.2.5 is installed and was driven through
`nox-cli-agent`, but every provider configured on this machine refused (expired OpenCode key,
exhausted OpenAI credits, Google quota, no Copilot models). NOX correctly turned that into ENV /
`needs_human` (FACTS F13). The planned `py-mini` comparison (≥ 6 tasks, 2 slots versus sequential:
wall clock, model calls, peak RAM, conflicts, resets) therefore has no numbers yet. The procedure is
in `docs/agents.md` → "Live run". Peak RAM of the `nox` process has not been measured either.

## Invariants

Every scenario run through the test harness (`Proj::run`) is followed by the invariant checker and
`nox replay`, so each scenario below also asserts:

- **I1–I4, I8, I9:** the log checker `nox_core::invariants::check`;
- **I10:** `exec::check_invariants` once the run has finished (no attempt worktree or branch left);
- **P15:** `nox replay` gives identical commands.

`nox replay` runs the same checks on a real project. `scenarios::invariant_checker_catches_tampered_logs`
shows the checker is not vacuous: tampered copies of a real log violate I1, I2, I3 and I4.
I5, I7 and I11 are property tests over random plans in `nox-core` (4a.3). I12 is
`scenarios::i12_crash_and_resume_reach_the_uninterrupted_tree` (same final tree after a crash at 3
event kinds) and `failures::crash_at_any_step_recovers_and_merges_each_task_once` (7 kinds).

The checker found one real bug while it was being added. A crash right after `IntegrationReset`
was logged left the culprit's old branch behind, because the branch deletion is a command derived
from the event. Recovery now deletes every run branch that no live attempt, queued merge or
unverified merge still needs. The first stress seed also showed that a checkpoint may verify a head
that later merges have already moved past. That is correct; I1 now checks that the commit was an
integration head and that every task it vouches for had merged by then.

## Scenario coverage

| scenario | test(s) |
|---|---|
| S1 happy path, acceptance | `scenarios::s01_happy_path` |
| S2 retry after a failing test, ladder, explain | `scenarios::s02_retry_after_a_failing_test` |
| S4 boundary violation | `scenarios::s04_boundary_violation` |
| S5 adapter crash | `failures::adapter_crash_is_a_free_restart` |
| S6 timeout | `failures::hung_adapter_hits_the_backend_timeout`, `failures::stalled_adapter_is_cancelled_as_timeout` |
| S7 ladder exhaustion, dependents blocked, exit 4 | `failures::repeated_failures_reach_r7_and_only_that_task_needs_a_human`, `parallel_run::needs_human_isolates_only_its_dependents` |
| S11 empty diff is a failure | `failures::no_changes_climbs_r0_then_succeeds_with_the_failure_in_the_prompt` |
| S12 flaky check | `scenarios::s12_flaky_check` |
| S13 missing program in a check | `scenarios::s13_missing_program_in_a_check` |
| P1 parallel, same tree, speedup | `scenarios::p01_parallel_speedup_and_same_tree_as_sequential`, `parallel_run::independent_tasks_run_concurrently_and_merge_linearly` |
| P3 merge conflict, requeue, hard edge | `merge_queue::conflict_names_the_merged_partner_and_leaves_the_branch_clean`, `nox-core parallel::conflict_policy_requeues_then_hard_edge_then_needs_human`, `merge_queue::foreign_commit_on_integration_is_divergence` |
| P4 semantic conflict after rebase | `scenarios::p04_semantic_conflict_reruns_on_the_new_head`, `merge_queue::red_post_rebase_checks_bounce_the_item_as_integration_failure` |
| P5 bisect among 5 merges, reset | `scenarios::p05_bisect_finds_the_culprit_among_five_merges`, `checkpoints::red_checkpoint_bisects_resets_and_reruns_only_the_culprit` |
| P7 starvation: a big task gets RAM before a stream of small ones | `nox-core parallel::starvation_guard_reserves_for_the_big_task`, `nox-core parallel::starvation_guard_saves_ram_for_a_big_task_on_another_endpoint` |
| P8 OOM lowers the cap to 1 | `scenarios::p08_oom_lowers_the_cap_to_one`, `nox-core parallel::oom_lowers_the_dynamic_cap_to_one` |
| P9 soft / hard pause | `parallel_run::soft_pause_lets_running_work_finish_then_resume_completes`, `parallel_run::hard_pause_cancels_without_counting`, `failures::ctrl_c_cancels_pauses_and_exits_130` |
| P10 crash with 3 in flight | `scenarios::p10_adapter_crash_with_three_in_flight` |
| P12 shared lock never overlaps | `parallel_run::overlapping_writes_and_shared_locks_never_run_together` |
| P13 dependency discovery | `failures::calling_an_unfinished_stub_adds_a_dependency_without_counting` |
| P14 stress | `stress::p14_stress` (nightly) |
| P15 replay | every harness run (`Proj::run`) |

P3 end to end: with disjoint declared write sets the scheduler never runs two tasks that could
touch the same file, and the write-jail rejects undeclared edits. A real content conflict therefore
needs a commit from outside NOX, which NOX treats as divergence and does not merge over. The conflict
path is tested at the merge-queue level and in the reducer.

Not in the Phase 4a scope: S3, S8–S10 and P2, P6–P8, P11 (the crash-and-resume part of S8 is
covered by I12 above; S8's 20-seed nightly run is not).
