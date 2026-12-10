# NOX — Neural Orchestration eXpert

NOX takes a goal, asks a planner model for a design and a task graph, and then runs coding
agents in parallel, each in its own git worktree. NOX decides whether an attempt worked from the
diff and the checks it runs, never from what the agent says. Finished tasks go through a serial
merge queue onto an integration branch, with checkpoints, bisect and a retry ladder when
something breaks.

Every decision is written to an append-only event log first, and the state is rebuilt from that
log, so a crashed or interrupted run can be resumed and replayed.

## Build

Requires the stable Rust toolchain (`rust-toolchain.toml`) and `git` on `PATH`.

```sh
cargo build --release
```

The binaries are `nox` (the CLI) and `nox-cli-agent` (the bundled adapter that drives a
coding-agent CLI such as OpenCode).

## Quick start

```sh
nox init                 # create .nox/, nox.toml and the database
nox doctor               # check git, adapters, model endpoints, free RAM
nox plan "<goal>"        # write the design prompt (exit 5: waiting for the planner reply)
nox plan --reply reply.md
nox approve              # integration branch, stubs/tests commit, decompose prompt
nox run                  # execute the accepted plan with parallel agents
nox status               # or: nox tasks, nox explain <task>, nox resume
```

`nox --help` lists every command. Exit codes (spec §2.9): 0 success, 1 unexpected error,
2 usage error, 3 validation failed, 4 run ended with unresolved tasks, 5 waiting for a human
(paste, approval or pause), 6 required tool missing, 7 resource guard, 130 interrupted.

## Layout

| Path | What it holds |
|---|---|
| `crates/nox-protocol` | Shared types: events, commands, task cards, adapter JSON-RPC |
| `crates/nox-core` | Pure control core: reducer, scheduler, ladder, failure classifier (no I/O) |
| `crates/nox-store` | Event log, projections, `nox.toml` config |
| `crates/nox-exec` | Processes, git, adapter host, provisioning |
| `crates/nox-verify` | Check runner |
| `crates/nox-intel` | Planner prompts and JSON extraction |
| `crates/nox-runtime` | The parallel run loop, workers, merge queue, subagents |
| `crates/nox-cli` | The `nox` command |
| `adapters/cli-agent` | `nox-cli-agent` |
| `crates/nox-testkit` | Mock adapter, scenario and stress tests |

The dependency rule between crates is enforced by `scripts/check_deps.sh`.

## Tests

```sh
sh scripts/ci.sh         # fmt, clippy -D warnings, tests, dependency rule
sh scripts/nightly.sh    # P14 stress run (slow)
```

All automated tests run offline with the mock adapter and fake agent scripts.

## Docs

- [docs/SPEC.md](docs/SPEC.md) — the build specification
- [docs/agents.md](docs/agents.md) — backends, adapters, subagents, resources
- [docs/PHASE-5A-STATUS.md](docs/PHASE-5A-STATUS.md) — what is done and what is next
- [DECISIONS.md](DECISIONS.md) and [OPEN_QUESTIONS.md](OPEN_QUESTIONS.md)

## License

AGPL-3.0-only, see [LICENSE](LICENSE).
