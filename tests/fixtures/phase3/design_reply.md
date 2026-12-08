Here is the design for extending `mini` with arithmetic and statistics helpers.

```json
{
  "design_version": 1,
  "summary": "Add subtract/multiply helpers in mini.ops and a mean helper in mini.stats, each covered by pytest tests.",
  "constraints": ["Python 3.10+", "no third-party runtime dependencies"],
  "tech": {
    "language": "python",
    "framework": null,
    "database": null,
    "libraries": [],
    "package_manager": "pip",
    "test_runner": ["pytest", "-q"],
    "lint_commands": [],
    "typecheck_commands": [],
    "build_commands": [],
    "impacted_test_argv": ["pytest", "-q", "{files}"]
  },
  "components": [
    {"id": "ops", "responsibility": "Integer arithmetic helpers.", "paths": ["mini/ops.py"], "depends_on": []},
    {"id": "stats", "responsibility": "Statistics over lists of numbers.", "paths": ["mini/stats.py"], "depends_on": []},
    {"id": "docs", "responsibility": "Usage documentation.", "paths": ["docs/USAGE.md"], "depends_on": ["ops", "stats"]}
  ],
  "layout": [
    "mini/ops.py",
    "mini/stats.py",
    "tests/test_ops.py",
    "tests/test_stats.py",
    "docs/USAGE.md",
    "docs/CONVENTIONS.md"
  ],
  "stubs": [
    {"path": "mini/ops.py", "content": "def subtract(a: int, b: int) -> int:\n    raise NotImplementedError\n\n\ndef multiply(a: int, b: int) -> int:\n    raise NotImplementedError\n"},
    {"path": "mini/stats.py", "content": "def mean(values: list[float]) -> float:\n    raise NotImplementedError\n"}
  ],
  "test_files": [
    {"path": "tests/test_ops.py", "content": "from mini.ops import multiply, subtract\n\n\ndef test_subtract() -> None:\n    assert subtract(5, 3) == 2\n\n\ndef test_multiply() -> None:\n    assert multiply(4, 3) == 12\n"},
    {"path": "tests/test_stats.py", "content": "import pytest\n\nfrom mini.stats import mean\n\n\ndef test_mean() -> None:\n    assert mean([1.0, 2.0, 3.0]) == 2.0\n\n\ndef test_mean_empty() -> None:\n    with pytest.raises(ValueError):\n        mean([])\n"}
  ],
  "contracts": [
    {"id": "C1", "kind": "function", "owner": "ops", "name": "subtract", "file": "mini/ops.py", "signature": "def subtract(a: int, b: int) -> int", "behavior": "Returns a - b.", "errors": []},
    {"id": "C2", "kind": "function", "owner": "ops", "name": "multiply", "file": "mini/ops.py", "signature": "def multiply(a: int, b: int) -> int", "behavior": "Returns a * b.", "errors": []},
    {"id": "C3", "kind": "function", "owner": "stats", "name": "mean", "file": "mini/stats.py", "signature": "def mean(values: list[float]) -> float", "behavior": "Arithmetic mean of values in input order.", "errors": ["ValueError when values is empty"]}
  ],
  "conventions": {
    "naming": "snake_case functions, lowercase module names",
    "errors": "raise ValueError for invalid input; never return None for errors",
    "dates": "not used",
    "logging": "no logging in library code",
    "imports": "absolute imports from the mini package",
    "other": ["type hints on every public function"]
  },
  "acceptance": [
    {"id": "A1", "description": "full test suite passes", "argv": ["pytest", "-q"], "timeout_s": 300}
  ],
  "risks": ["float rounding in mean"]
}
```

Let me know if you want any changes.
