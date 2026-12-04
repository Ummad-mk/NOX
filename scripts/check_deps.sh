#!/bin/sh
# Dependency rule gate (NOX spec 1.6 + Phase 0). POSIX sh, no network.
# Usage: check_deps.sh [workspace_root]
set -eu

ROOT=${1:-.}
CRATES="$ROOT/crates"
fail=0
err() { echo "check_deps: $*" >&2; fail=1; }

CORE_TOML="$CRATES/nox-core/Cargo.toml"
CORE_SRC="$CRATES/nox-core/src"

# 1. nox-core must not list any I/O crate
for dep in tokio reqwest ureq rusqlite tracing-subscriber; do
    if [ -f "$CORE_TOML" ] && grep -Eq "^[[:space:]]*$dep[[:space:]]*=|^\[dependencies\.$dep\]" "$CORE_TOML"; then
        err "nox-core must not depend on $dep"
    fi
done

# 2. nox-core source must not touch I/O / clock / randomness
if [ -d "$CORE_SRC" ]; then
    for pat in 'std::fs' 'std::process' 'std::net' 'SystemTime' 'Instant::now' 'rand::'; do
        if grep -rF "$pat" "$CORE_SRC" >/dev/null 2>&1; then
            err "nox-core source must not contain: $pat"
        fi
    done
fi

# 3. no upward dependency against Section 1.6 order
allowed_for() {
    case "$1" in
        nox-protocol) echo "" ;;
        nox-core) echo "nox-protocol" ;;
        nox-store|nox-index|nox-exec|nox-verify|nox-intel) echo "nox-protocol nox-core" ;;
        nox-runtime) echo "nox-protocol nox-core nox-store nox-index nox-exec nox-verify nox-intel" ;;
        nox-cli|nox-tui) echo "nox-protocol nox-runtime" ;;
        nox-testkit) echo "nox-protocol nox-core nox-store nox-index nox-exec nox-verify nox-intel nox-runtime" ;;
        *) echo "" ;;
    esac
}

for toml in "$CRATES"/*/Cargo.toml; do
    [ -f "$toml" ] || continue
    crate=$(basename "$(dirname "$toml")")
    allowed=$(allowed_for "$crate")
    deps=$(grep -E '^[[:space:]]*nox-[a-z]+[[:space:]]*=' "$toml" | sed -E 's/^[[:space:]]*(nox-[a-z]+).*/\1/' || true)
    for dep in $deps; do
        [ "$dep" = "$crate" ] && continue
        ok=0
        for a in $allowed; do
            [ "$a" = "$dep" ] && ok=1
        done
        if [ "$ok" -eq 0 ]; then
            err "$crate must not depend upward on $dep"
        fi
    done
done

if [ "$fail" -ne 0 ]; then
    echo "check_deps: FAILED" >&2
    exit 1
fi
echo "check_deps: OK"
