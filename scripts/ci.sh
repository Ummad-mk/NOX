#!/bin/sh
# CI gate (NOX Phase 0): fmt -> clippy -> test -> dependency rule. In order.
set -eu

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --workspace
"$ROOT/scripts/check_deps.sh" "$ROOT"
sh "$ROOT/scripts/test_check_deps.sh"
