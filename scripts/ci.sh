#!/bin/sh
# Quality gates in order (NOX spec Phase 0). Run from repo root: sh scripts/ci.sh
set -eu

cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --workspace
sh scripts/check_deps.sh
sh scripts/test_check_deps.sh
