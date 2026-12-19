#!/usr/bin/env bash
# Offline self-test for check_fixture_pairing.sh (Issue #988).
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "\${BASH_SOURCE[0]}")" && pwd)"
CHECKER="$SCRIPT_DIR/check_fixture_pairing.sh"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

cd "$tmp"
git init -q
git config user.name "Fixture Pairing Test"
git config user.email "fixture-pairing@example.invalid"
mkdir -p tests/testdata/bindings ts-differential-tests/fixtures
printf 'base\n' > tests/testdata/bindings/sample.json
printf 'base\n' > ts-differential-tests/fixtures.test.js
git add .
git commit -qm "base fixtures"
git branch -M main
git checkout -qb pull-request

printf 'rust-only change\n' >> tests/testdata/bindings/sample.json
git add tests/testdata/bindings/sample.json
git commit -qm "change Rust fixture"

if "$CHECKER" main >/dev/null 2>&1; then
  echo "error: fixture pairing gate accepted a Rust-only fixture change" >&2
  exit 1
fi

printf 'matching TypeScript update\n' >> ts-differential-tests/fixtures.test.js
git add ts-differential-tests/fixtures.test.js
git commit -qm "pair TypeScript decoder update"
"$CHECKER" main >/dev/null

echo "fixture pairing self-test passed (Rust-only change rejected; paired change accepted)"
