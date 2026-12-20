#!/usr/bin/env bash
# Version parity check (Issue #975).
#
# `CONTRACT_VERSION` in `src/lib.rs`, `[package].version` in Cargo.toml and the
# top versioned heading in `CHANGELOG.md` must all carry the same version so a
# release cannot ship with a stale on-chain version.
#
# Usage: ./scripts/check_version_parity.sh
#
# VERSION_PARITY_ROOT overrides the repository root (used by
# scripts/test_check_version_parity.sh to point the check at fixture copies).
set -euo pipefail

ROOT="${VERSION_PARITY_ROOT:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)}"
cd "$ROOT"

PKG_VERSION="$(awk '
  /^\[package\]/ { in_package = 1; next }
  /^\[/ { in_package = 0 }
  in_package && /^version[[:space:]]*=/ {
    if (match($0, /"[^"]+"/)) {
      print substr($0, RSTART + 1, RLENGTH - 2)
      exit
    }
  }
' Cargo.toml)"

CONTRACT_VERSION="$(awk '
  /pub const CONTRACT_VERSION: Version = Version \{/ { found = 1; next }
  found && /major:/ {
    line = $0; gsub(/[^0-9]/, "", line); major = line
  }
  found && /minor:/ {
    line = $0; gsub(/[^0-9]/, "", line); minor = line
  }
  found && /patch:/ {
    line = $0; gsub(/[^0-9]/, "", line); patch = line
  }
  found && /\};/ {
    printf "%s.%s.%s\n", major, minor, patch
    exit
  }
' src/lib.rs)"

CHANGELOG_VERSION="$(grep -m1 -E '^## \[[0-9]+\.[0-9]+\.[0-9]+\]' CHANGELOG.md 2>/dev/null \
  | sed -E 's/^## \[([0-9]+\.[0-9]+\.[0-9]+)\].*/\1/' || true)"

fail=0

if [[ -z "$PKG_VERSION" ]]; then
  printf 'version-parity: could not read [package].version from Cargo.toml\n' >&2
  fail=1
fi

if [[ -z "$CONTRACT_VERSION" ]]; then
  printf 'version-parity: could not read CONTRACT_VERSION from src/lib.rs\n' >&2
  fail=1
fi

if [[ -z "$CHANGELOG_VERSION" ]]; then
  printf 'version-parity: CHANGELOG.md has no top versioned heading (## [x.y.z])\n' >&2
  fail=1
fi

if [[ "$fail" -eq 0 ]]; then
  if [[ "$CONTRACT_VERSION" != "$PKG_VERSION" ]]; then
    printf 'version-parity: CONTRACT_VERSION (%s) != Cargo.toml package version (%s)\n' \
      "$CONTRACT_VERSION" "$PKG_VERSION" >&2
    fail=1
  fi

  if [[ "$CHANGELOG_VERSION" != "$CONTRACT_VERSION" ]]; then
    printf 'version-parity: top CHANGELOG.md heading (%s) != CONTRACT_VERSION (%s)\n' \
      "$CHANGELOG_VERSION" "$CONTRACT_VERSION" >&2
    fail=1
  fi
fi

if [[ "$fail" -ne 0 ]]; then
  printf 'version-parity: align CONTRACT_VERSION, Cargo.toml and the top CHANGELOG.md heading before release.\n' >&2
  exit 1
fi

printf 'version-parity: OK (%s matches Cargo.toml, CONTRACT_VERSION and CHANGELOG.md)\n' "$CONTRACT_VERSION"
