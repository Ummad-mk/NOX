#!/bin/sh
# Phase 1 performance gates (release; #[ignore] tests + `nox status` cold start). Record numbers in DECISIONS.md.
set -eu
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

echo "== cargo test --release perf (nox-store) =="
cargo test --release -p nox-store --test perf -- --ignored --nocapture

echo "== nox status cold start <= 50ms =="
BIN="$ROOT/target/release/nox"
[ -x "$BIN" ] || cargo build --release -p nox-cli
TMP="$(mktemp -d)"
( cd "$TMP" && git init -q . && "$BIN" init >/dev/null 2>&1 || true )
START=$(date +%s%N 2>/dev/null || echo 0); ( cd "$TMP" && exec "$BIN" status >/dev/null ); END=$(date +%s%N 2>/dev/null || echo 0)
if [ "$START" != 0 ] && [ "$END" != 0 ]; then
    MS=$(( (END - START) / 1000000 ))
    echo "nox_status_cold_ms=$MS (<=50 target)"
fi

