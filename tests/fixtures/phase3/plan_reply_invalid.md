Two independent tasks that both write mini/ops.py (P7) and no group for T2 (P4).

```json
{
  "plan_version": 1,
  "design_version": 1,
  "tasks": [
    {
      "id": "T1", "title": "subtract", "kind": "implement", "component": "ops", "goal": "subtract",
      "depends_on": [], "conflicts_with": [], "files_write": ["mini/ops.py"], "files_read": [],
      "contracts": ["C1", "C2"], "locks": [], "steps": [], "boundaries": [], "hints": [], "examples": [], "pitfalls": [],
      "checks": [{"type": "command", "id": "T1-c1", "tier": "O4", "argv": ["pytest", "-q"], "cwd": ".", "timeout_s": 60, "expect": {"exit_code": 0}}],
      "difficulty": 1, "est_context_tokens": 100
    },
    {
      "id": "T2", "title": "mean", "kind": "implement", "component": "stats", "goal": "mean",
      "depends_on": [], "conflicts_with": [], "files_write": ["mini/ops.py", "mini/stats.py"], "files_read": [],
      "contracts": ["C3"], "locks": [], "steps": [], "boundaries": [], "hints": [], "examples": [], "pitfalls": [],
      "checks": [{"type": "command", "id": "T2-c1", "tier": "O4", "argv": ["pytest", "-q"], "cwd": ".", "timeout_s": 60, "expect": {"exit_code": 0}}],
      "difficulty": 1, "est_context_tokens": 100
    }
  ],
  "groups": [{"id": "G1", "name": "all", "task_ids": ["T1"], "integration_checks": []}]
}
```
