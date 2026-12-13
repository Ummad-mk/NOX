# Coding agents and subagents

NOX runs every attempt through an adapter process that speaks the NOX adapter protocol
(line-delimited JSON-RPC, see `crates/nox-protocol`). The bundled adapter `nox-cli-agent`
drives a coding-agent CLI inside the attempt's own git worktree. NOX then decides the outcome
from the diff and the checks, never from what the agent says.

## Backends

Each `[[agents.backends]]` entry is one pool of agents:

```toml
[[agents.backends]]
id = "oc"              # also the scheduler key: `slots` attempts run here at once
profile = "opencode"   # opencode | antigravity | grok-build | custom
model = "openai/gpt-5" # passed as the CLI's model flag; empty → the CLI's default
slots = 2
kinds = ["implement", "refactor", "test"]   # empty → every task kind
env = ["OPENAI_API_KEY"]                     # extra variables passed through

[[agents.backends]]
id = "gb"
profile = "grok-build"
slots = 1
kinds = ["docs", "config"]
```

A ready task goes to the backend that accepts its kind and has the most free slots. Mixing
several CLIs in one run therefore needs nothing more than several entries.

### Escalation: `rank` and `default_level`

When a task keeps failing, ladder rung R5 moves it to a stronger backend:

```toml
[[agents.backends]]
id = "small"
rank = 1               # higher = stronger; default 0

[[agents.backends]]
id = "big"
rank = 2
default_level = 5      # level (1..=5) the task restarts at there; 0 → keep its level
```

R5 picks the lowest rank above the task's current one among the backends that accept its kind
(ties: by id). From then on the task may only run on that rank or higher. With no stronger
backend the rung is skipped.

### Resources: slots, local models and RAM

A backend never runs more than `slots` attempts at once, and the whole run never more than
`[parallel] max_parallel_agents`. A backend that serves a model on this machine also reserves RAM
for every attempt it is granted:

```toml
[[agents.backends]]
id = "local"
profile = "opencode"
model = "ollama/qwen3-coder"
slots = 2
kind = "local"                 # local | cloud (default); cloud attempts cost no local RAM
context_window_tokens = 32768  # split evenly over the slots
ram_per_1k_ctx_mb = 120        # KV cache per 1k tokens of a slot's context
ram_base_mb = 18000            # weights, counted by the first active attempt only
```

One attempt on `local` reserves `120 × (32768 / 2) / 1000 ≈ 1966` MB, plus 18000 MB when no other
attempt holds that model. NOX samples free RAM every few seconds and subtracts what it granted since
the last sample. It only grants when at least `[parallel] min_free_ram_mb` would remain. When RAM
holds every ready task back for 60 s, the run stops with exit 7 (`resume` continues it). Check sets
also wait (up to 60 s, polling every second) until `min_free_ram_mb` is free before they start.

### Cloud capacity: buckets, backoff, circuit breaker

A cloud backend can also limit how often it is used:

```toml
[[agents.backends]]
id = "cloud"
rpm_limit = 60              # grants per minute (0 = unlimited)
tpm_limit = 200000          # tokens per minute from finished attempts (0 = unlimited)
daily_request_cap = 1000    # grants per UTC date (0 = unlimited)
```

NOX counts grants and tokens from the event log (same windows on replay). On a 429 the adapter
puts `retry_after_s` in the error `data` when the CLI says so; otherwise NOX backs off 5, 15, 45,
120, 300 s (+0–20 % jitter, configurable as `[parallel] backoff_s`). Five consecutive endpoint
failures open a circuit for `[parallel] circuit_open_s` (default 10 min); a successful probe closes
it. While an endpoint is held, or has been saturated for `reroute_after_ticks`, the task asks for
another backend that accepts its kind. If every ready task waits on a held endpoint for
`[limits] stall_timeout_s`, NOX notifies and pauses.

| profile | command line | output |
|---|---|---|
| `opencode` | `opencode run --format json --auto [-m <model>] [--agent <subagent>] <prompt>` | JSON events → progress, final text, tokens |
| `grok-build` | `grok --prompt <prompt> [--model <model>]` (unverified) | passed through as progress |
| `antigravity` | `antigravity --prompt-file <file> [--model <model>]` (unverified) | passed through as progress |
| `custom` | `--exec` required | passed through as progress |

`NOX_OPENCODE_BIN`, `NOX_GROK_BIN` and `NOX_ANTIGRAVITY_BIN` replace the agent binary. Any profile's
command line can be replaced with `--exec`, a JSON array whose placeholders are `{prompt}`,
`{prompt_file}` (a temp file outside the worktree), `{model}`, `{agent}` and `{workdir}`. An
element that is only an empty placeholder is dropped, together with a `--flag` right before it:

```toml
[[agents.backends]]
id = "grok"
profile = "grok-build"
command = ["nox-cli-agent", "--profile", "grok-build",
           "--exec", '["grok", "-p", "{prompt}", "--model", "{model}"]']
```

When the agent cannot work (binary missing, key expired, quota or credits exhausted, not logged
in), the adapter answers with error `AGENT_ENV` and the task goes to `needs_human` immediately.
Rate limits and unreachable providers are retried for free. `nox doctor` shows each backend,
whether its agent CLI is on `PATH`, and the subagent charters.

## Subagents (X-agents)

[X-agents](https://github.com/Ummad-mk/X-agents) charters give each task kind a role prompt:

```toml
[subagents]
enabled = true
source = "https://github.com/Ummad-mk/X-agents"   # or a local directory
ref = ""                      # branch, tag or commit; empty = default branch
implement = "modular-coder"   # also used for stub tasks
refactor = "modular-coder"
test = "test-writer"
docs = "doc-writer"
config = "devops"
```

`nox subagents --sync` fetches a git source (at `ref`) into `.nox/cache/x-agents`, records the
commit and a hash of every entry in `.nox/subagents.lock`, and prints what was added, removed or
changed since the previous sync. Runs never touch the network: they check the cache out at the
locked commit, so a project keeps the same charters until you sync again.

The source is read generically, so agents, skills and commands added upstream later need no NOX
change:

- agents: `agents/**/*.md` (or `agent/`; a flat repository of `*.md` files also works);
- skills: `skills/<id>/SKILL.md` plus everything else in that directory;
- commands: `commands/*.md`.

Frontmatter keys NOX does not use are kept, not rejected; a BOM and CRLF line endings are fine.

| Command | Shows |
| --- | --- |
| `nox subagents [--sync]` | task kind → agent mapping, missing agents |
| `nox subagents list` | every agent, skill and command |
| `nox subagents show <id>` | one entry in full |

A mapped agent that the catalog does not have is a warning (in `nox subagents`, `nox doctor` and
the run output); the task runs without a charter.

- **OpenCode backends:** the charter is installed in the attempt worktree as
  `.opencode/agent/nox-<name>.md` (`mode: primary`) and selected with `--agent nox-<name>`. It is
  removed before NOX commits the attempt.
- **Every other backend:** the charter text is placed at the top of the task prompt.

### Which agent a task gets

1. `subagent` on the task card, when the plan names a catalog agent (the decompose prompt lists the
   catalog's agents and skills in an `<agents>` block; a task may also add `skills`);
2. the `[subagents]` mapping for the task's kind;
3. the agent whose description and "Owns:" lines best match the task's kind, title, goal and steps
   (so a new upstream agent is used without a config change);
4. none.

Unknown agent or skill names in a plan are lint warnings (`SUBAGENT_UNKNOWN`, `SKILL_UNKNOWN`); the
task falls back to the next rule. Whenever a task has an agent, its prompt starts with a fixed
"NOX task mode" paragraph that tells the agent to skip the roll-call, greeting and identity table
X-agents charters ask for, and to just do the work.

### Provider switch: X-agents or the IDE's own agents

```toml
[subagents]
provider = "x-agents"   # x-agents | ide | auto | off
```

- `x-agents`: the catalog from `source` (above).
- `ide`: agents and skills already installed for your IDEs and agent CLIs.
- `auto`: IDE agents when any are found, else X-agents.
- `off`: no agents.

Switch without editing `nox.toml`: `nox subagents use ide` saves the choice in
`.nox/settings.toml` (a layer over `nox.toml`). For one run only: `nox run --subagents x-agents`.
The provider in use is shown by `nox run` (`run_started`), the run report, `nox doctor` and
`nox subagents`.

IDE directories searched (first match of an id wins; project directories before user ones):

| IDE / CLI | agents | skills |
| --- | --- | --- |
| opencode | `.opencode/agent(s)`, `~/.config/opencode/agent(s)` | `.opencode/skills`, `~/.config/opencode/skills` |
| claude-code | `.claude/agents`, `~/.claude/agents` | `.claude/skills`, `~/.claude/skills` |
| cursor | `.cursor/agents`, `~/.cursor/agents` | |
| antigravity (UNVERIFIED) | `~/.gemini/config/plugins/*/agents` | `~/.gemini/config/plugins/*/skills` |
| grok-build (UNVERIFIED) | `.grok/agents`, `~/.grok/agents` | |

The table is data: replace it with your own `[[subagents.ide]]` entries
(`name`, `agents = [...]`, `skills = [...]`, optional `profile`; `~/` is your home, `*` matches any
directory). An agent from a user-level OpenCode directory that OpenCode can select itself
(`mode` other than `subagent`) is passed by name with nothing copied; any other agent is installed
or put in the prompt as described above.

### Skills

A charter's skills (frontmatter `skills:` or the X-agents body line `- Skills: a, b`) are looked up
in the catalog's `skills/` and given to the agent:

- a backend with a skills directory gets each skill directory copied into the attempt worktree
  (`.opencode/skills/<id>/` for `opencode`; set `skills_dir = ".claude/skills"` on a backend that
  wraps a Claude-style CLI) and the prompt only lists them;
- every other backend gets the skill names and descriptions in the prompt, plus the bodies while
  they fit `[subagents] max_skills_tokens` (default 3000).

Installed skills, like the agent file, are removed before NOX commits the attempt.
`[subagents] skills = false` turns this off.

## Live run

Run this once a provider key works. It is the procedure for the open question "Live agent run
BLOCKED by credentials" in `OPEN_QUESTIONS.md`.

1. `opencode auth login` (or export the provider key and list it in the backend's `env`), then
   `opencode run --format json "say ok"` must print a `text` event, not an `error` event.
2. In a scratch git repo: `nox init`, set one `opencode` backend with `slots = 2`, then
   `nox subagents --sync`. `nox doctor` should show PASS for `agent_cli` and `subagents`.
3. `nox plan "<small goal with 2-3 independent files>"`, answer the planner prompts, `nox approve --yes`.
4. `nox run`. Expect `dispatched` lines for two tasks at once, `merged` lines, a green final
   checkpoint and exit 0. `.nox/reports/R1.md` lists the attempts and the backend per task.
5. Review the integration branch (`git log nox/R1/integration`) and merge it yourself.

Record the OpenCode version, the model, the wall time and the result in `docs/FACTS.md`.
