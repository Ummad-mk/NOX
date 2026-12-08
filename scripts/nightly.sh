#!/bin/sh
# Nightly (not per-commit): P14 stress, 200 tasks x 4 slots x 50 seeds (spec 8.13).
# Override with NOX_STRESS_SEEDS / NOX_STRESS_TASKS / NOX_STRESS_FIRST_SEED.
set -eu

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

NOX_STRESS_SEEDS="${NOX_STRESS_SEEDS:-50}" \
NOX_STRESS_TASKS="${NOX_STRESS_TASKS:-200}" \
    cargo test --release -p nox-testkit --test stress -- --ignored --nocapture
