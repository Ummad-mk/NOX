```json
{
  "plan_version": 1,
  "design_version": 1,
  "tasks": [
    {
      "id": "T1", "title": "Implement subtract and multiply", "kind": "implement", "component": "ops",
      "goal": "Implement subtract and multiply in mini/ops.py so tests/test_ops.py passes.",
      "depends_on": [], "conflicts_with": [],
      "files_write": ["mini/ops.py"], "files_read": ["tests/test_ops.py"],
      "contracts": ["C1", "C2"], "locks": [],
      "steps": ["Replace the NotImplementedError bodies"], "boundaries": ["Do not edit tests"],
      "hints": [], "examples": [{"input": "subtract(5, 3)", "output": "2"}], "pitfalls": [],
      "checks": [
        {"type": "command", "id": "T1-c1", "tier": "O4", "argv": ["pytest", "-q", "tests/test_ops.py"], "cwd": ".", "timeout_s": 120, "expect": {"exit_code": 0}},
        {"type": "signature", "id": "T1-c2", "tier": "O3", "contract": "C1"}
      ],
      "difficulty": 1, "est_context_tokens": 800
    },
    {
      "id": "T2", "title": "Implement mean", "kind": "implement", "component": "stats",
      "goal": "Implement mean in mini/stats.py so tests/test_stats.py passes.",
      "depends_on": [], "conflicts_with": [],
      "files_write": ["mini/stats.py"], "files_read": ["tests/test_stats.py"],
      "contracts": ["C3"], "locks": [],
      "steps": ["Raise ValueError on empty input", "Return sum / len"], "boundaries": ["Do not edit tests"],
      "hints": [], "examples": [], "pitfalls": ["empty list"],
      "checks": [
        {"type": "command", "id": "T2-c1", "tier": "O4", "argv": ["pytest", "-q", "tests/test_stats.py"], "cwd": ".", "timeout_s": 120, "expect": {"exit_code": 0}}
      ],
      "difficulty": 2, "est_context_tokens": 700
    },
    {
      "id": "T3", "title": "Document the helpers", "kind": "docs", "component": "docs",
      "goal": "Write docs/USAGE.md with one example per helper.",
      "depends_on": ["T1", "T2"], "conflicts_with": [],
      "files_write": ["docs/USAGE.md"], "files_read": ["mini/ops.py", "mini/stats.py"],
      "contracts": [], "locks": [],
      "steps": [], "boundaries": [], "hints": [], "examples": [], "pitfalls": [],
      "checks": [
        {"type": "file_exists", "id": "T3-c1", "tier": "O1", "path": "docs/USAGE.md"}
      ],
      "difficulty": 1, "est_context_tokens": 500
    }
  ],
  "groups": [
    {"id": "G1", "name": "helpers", "task_ids": ["T1", "T2"],
     "integration_checks": [
       {"type": "command", "id": "G1-c1", "tier": "O5", "argv": ["pytest", "-q"], "cwd": ".", "timeout_s": 300, "expect": {"exit_code": 0}}
     ]},
    {"id": "G2", "name": "docs", "task_ids": ["T3"], "integration_checks": []}
  ]
}
```
