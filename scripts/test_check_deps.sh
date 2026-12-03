#!/bin/sh
# Prove check_deps.sh fails on deliberately bad fixtures.
set -eu

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
CHECK="$ROOT/scripts/check_deps.sh"
FIX="$ROOT/scripts/tests/fixtures"

for bad in bad-io-dep bad-upward-dep; do
    if sh "$CHECK" "$FIX/$bad" >/dev/null 2>&1; then
        echo "test_check_deps: ERROR: $bad was NOT rejected" >&2
        exit 1
    fi
done

# Sanity: real tree passes.
sh "$CHECK" "$ROOT" >/dev/null
echo "test_check_deps: OK"
