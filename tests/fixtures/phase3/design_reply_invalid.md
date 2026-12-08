Sure! Here's a design:

```json
{
  "design_version": 1,
  "summary": "Arithmetic helpers.",
  "constraints": [],
  "tech": {
    "language": "python", "framework": null, "database": null, "libraries": [],
    "package_manager": "pip", "test_runner": ["pytest", "-q"],
    "lint_commands": [], "typecheck_commands": [], "build_commands": [], "impacted_test_argv": null
  },
  "components": [
    {"id": "ops", "responsibility": "Arithmetic.", "paths": ["mini/ops.py"], "depends_on": []}
  ],
  "layout": ["mini/ops.py"],
  "stubs": [],
  "test_files": [],
  "contracts": [
    {"id": "C1", "kind": "function", "owner": "ops", "name": "subtract", "file": "mini/ops.py", "signature": "def subtract(a: int, b: int) -> int", "behavior": "a - b", "errors": []}
  ],
  "conventions": {"naming": "snake_case", "errors": "ValueError", "dates": "-", "logging": "-", "imports": "absolute", "other": []},
  "acceptance": [],
  "risks": []
}
```
