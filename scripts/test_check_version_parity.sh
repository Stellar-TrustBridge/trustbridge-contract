#!/usr/bin/env bash
# Unit tests for scripts/check_version_parity.sh (Issue #1052).
#
# Exercises the parity gate against temporary copies of Cargo.toml, src/lib.rs
# and CHANGELOG.md: all-equal, Cargo-only bump, lib-only bump, missing
# changelog heading, and pre-release suffix cases, asserting exact messages
# and exit codes.
#
# Usage: bash scripts/test_check_version_parity.sh

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

FAILED=0
fail() { printf 'test_check_version_parity: FAIL: %s\n' "$1" >&2; FAILED=1; }

# write_fixture <dir> <cargo-version> <lib-version> <changelog-heading>
write_fixture() {
    local dir="$1" cargo="$2" lib="$3" heading="$4"
    mkdir -p "$dir/src"
    cat > "$dir/Cargo.toml" <<EOF
[package]
name = "trustbridge-contract"
version = "$cargo"
edition = "2021"
EOF
    local major minor patch
    IFS=. read -r major minor patch <<< "$lib"
    cat > "$dir/src/lib.rs" <<EOF
pub const CONTRACT_VERSION: Version = Version {
    major: $major,
    minor: $minor,
    patch: $patch,
};
EOF
    if [[ -n "$heading" ]]; then
        printf '# Changelog\n\n## [%s] - 2026-09-26\n' "$heading" > "$dir/CHANGELOG.md"
    else
        printf '# Changelog\n\n## Unreleased\n' > "$dir/CHANGELOG.md"
    fi
}

# run_case <name> <expected-exit> <cargo> <lib> <heading>
# Captures combined output in $TMP/<name>.out and returns the exit code.
run_case() {
    local name="$1" expected="$2" cargo="$3" lib="$4" heading="$5"
    local dir="$TMP/$name"
    write_fixture "$dir" "$cargo" "$lib" "$heading"
    local out="$TMP/$name.out"
    local rc=0
    VERSION_PARITY_ROOT="$dir" bash scripts/check_version_parity.sh > "$out" 2>&1 || rc=$?
    if [[ "$rc" -ne "$expected" ]]; then
        fail "$name: expected exit $expected, got $rc"
        sed 's/^/  /' "$out" >&2
    fi
    echo "$out"
}

# ── 1. all-equal ─────────────────────────────────────────────────────────────
OUT="$(run_case all_equal 0 1.1.0 1.1.0 1.1.0)"
grep -qF 'version-parity: OK (1.1.0 matches Cargo.toml, CONTRACT_VERSION and CHANGELOG.md)' "$OUT" \
    || fail "all_equal: missing OK summary line"

# ── 2. Cargo bumped only ─────────────────────────────────────────────────────
OUT="$(run_case cargo_only 1 1.2.0 1.1.0 1.1.0)"
grep -qF 'version-parity: CONTRACT_VERSION (1.1.0) != Cargo.toml package version (1.2.0)' "$OUT" \
    || fail "cargo_only: missing CONTRACT_VERSION/Cargo mismatch message"
grep -qF 'version-parity: align CONTRACT_VERSION, Cargo.toml and the top CHANGELOG.md heading before release.' "$OUT" \
    || fail "cargo_only: missing alignment guidance line"

# ── 3. lib bumped only ───────────────────────────────────────────────────────
OUT="$(run_case lib_only 1 1.1.0 1.2.0 1.1.0)"
grep -qF 'version-parity: CONTRACT_VERSION (1.2.0) != Cargo.toml package version (1.1.0)' "$OUT" \
    || fail "lib_only: missing CONTRACT_VERSION/Cargo mismatch message"
grep -qF 'version-parity: align CONTRACT_VERSION, Cargo.toml and the top CHANGELOG.md heading before release.' "$OUT" \
    || fail "lib_only: missing alignment guidance line"

# ── 4. changelog missing heading ─────────────────────────────────────────────
OUT="$(run_case changelog_missing 1 1.1.0 1.1.0 '')"
grep -qF 'version-parity: CHANGELOG.md has no top versioned heading (## [x.y.z])' "$OUT" \
    || fail "changelog_missing: missing no-heading message"
grep -qF 'version-parity: align CONTRACT_VERSION, Cargo.toml and the top CHANGELOG.md heading before release.' "$OUT" \
    || fail "changelog_missing: missing alignment guidance line"

# ── 5. pre-release suffix ────────────────────────────────────────────────────
# The heading regex only matches bare x.y.z, so a pre-release heading is
# reported as missing rather than silently accepted.
OUT="$(run_case prerelease 1 1.1.0 1.1.0 1.1.0-rc.1)"
grep -qF 'version-parity: CHANGELOG.md has no top versioned heading (## [x.y.z])' "$OUT" \
    || fail "prerelease: pre-release heading must be rejected as missing"

if (( FAILED )); then
    echo "test_check_version_parity: FAILED — see above." >&2
    exit 1
fi

echo "test_check_version_parity: OK — parity, mismatch, missing-heading and pre-release behavior verified"
