#!/bin/sh
# check_deps.sh must pass on the real tree and FAIL on a deliberately bad fixture.
set -eu

HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)

sh "$HERE/check_deps.sh" "$ROOT"

if sh "$HERE/check_deps.sh" "$HERE/fixtures/check-deps-bad"; then
    echo "test_check_deps: FAILED (bad fixture passed)" >&2
    exit 1
fi
echo "test_check_deps: OK"
