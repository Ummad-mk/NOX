#!/bin/sh
# Dependency-rule enforcement (NOX spec Section 1.6 + Phase 0).
# Usage: check_deps.sh [repo_root]   (default: repo root = parent of scripts/)
set -eu

ROOT=${1:-"$(cd "$(dirname "$0")/.." && pwd)"}
CRATES="$ROOT/crates"
fail=0

err() { echo "check_deps: ERROR: $*" >&2; fail=1; }

CORE_TOML="$CRATES/nox-core/Cargo.toml"
if [ -f "$CORE_TOML" ]; then
    for bad in tokio reqwest ureq rusqlite tracing-subscriber; do
        if grep -Eq "^[[:space:]]*$bad([[:space:]]|=|\.|\")" "$CORE_TOML"; then
            err "nox-core lists forbidden I/O dependency '$bad'"
        fi
    done
fi

CORE_SRC="$CRATES/nox-core/src"
if [ -d "$CORE_SRC" ]; then
    for pat in 'std::fs' 'std::process' 'std::net' 'SystemTime' 'Instant::now' 'rand::'; do
        if grep -Rq -- "$pat" "$CORE_SRC"; then
            err "nox-core source contains forbidden '$pat'"
        fi
    done
fi

# Per-crate allowed nox-* dependencies.
for toml in "$CRATES"/*/Cargo.toml; do
    [ -f "$toml" ] || continue
    crate=$(grep -E '^name[[:space:]]*=' "$toml" | head -n1 | sed -E 's/^name[[:space:]]*=[[:space:]]*"([^"]+)".*/\1/')
    case "$crate" in
        nox-protocol) allowed="" ;;
        nox-core) allowed="nox-protocol regex blake3 toml serde serde_json" ;;
        nox-store|nox-index|nox-exec|nox-verify|nox-intel) allowed="nox-protocol nox-core" ;;
        nox-runtime) allowed="nox-protocol nox-core nox-store nox-index nox-exec nox-verify nox-intel" ;;
        nox-cli|nox-tui) allowed="nox-runtime nox-protocol" ;;
        nox-testkit) allowed="*" ;;
        *) allowed="" ;;
    esac
    [ "$allowed" = "*" ] && continue
    deps=$(grep -oE '^nox-[a-z-]+[[:space:]]*(\.|=)' "$toml" | sed -E 's/[[:space:]]*(\.|=)$//' || true)
    for dep in $deps; do
        [ "$dep" = "$crate" ] && err "$crate depends on itself"
        ok=0
        for a in $allowed; do [ "$a" = "$dep" ] && ok=1; done
        [ $ok -eq 1 ] || err "$crate depends on '$dep' which violates the dependency rule"
    done
done

if [ $fail -ne 0 ]; then
    echo "check_deps: FAILED" >&2
    exit 1
fi
echo "check_deps: OK"

