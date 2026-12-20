#!/usr/bin/env bash
# Self-test for scripts/check_export_layout.sh (Issue #1051).
#
# Feeds the checker a matching layout plus three distinct failure shapes
# (reordered field, changed integer width, removed field) and asserts each
# produces a clear, non-zero failure. Runs locally with no network access.
#
# Usage: ./scripts/test_check_export_layout.sh
# Exit status: 0 all cases behaved as expected, 1 a case regressed.

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CHECKER="$ROOT/scripts/check_export_layout.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

if ! command -v jq >/dev/null 2>&1; then
  echo "ERROR: jq is required to run the export layout self-test." >&2
  exit 2
fi

# Matching layout: field order, types, and u32 registered_at all conform.
cat >"$TMP/matching.json" <<'JSON'
{
  "schema_version": 1,
  "contract_id": "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD2KM",
  "network": "testnet",
  "exported_at": "2026-01-01T00:00:00Z",
  "count": 1,
  "records": [
    {
      "github_username": "octocat",
      "stellar_address": "GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF",
      "verified": true,
      "registered_at": 1732800000
    }
  ]
}
JSON

# Reordered field: record keys swapped out of the pinned order.
jq '.records[0] = {stellar_address: .records[0].stellar_address, github_username: .records[0].github_username, verified: .records[0].verified, registered_at: .records[0].registered_at}' \
  "$TMP/matching.json" >"$TMP/reordered.json"

# Changed integer width: registered_at no longer fits an unsigned 32-bit value.
jq '.records[0].registered_at = 4294967296' "$TMP/matching.json" >"$TMP/width.json"

# Removed field: record is missing registered_at.
jq 'del(.records[0].registered_at)' "$TMP/matching.json" >"$TMP/removed.json"

failures=0

expect_ok() {
  local name="$1" file="$2" out
  if out="$("$CHECKER" "$file" 2>&1)"; then
    echo "PASS: $name accepted"
  else
    echo "FAIL: $name should have passed but exited non-zero:" >&2
    echo "$out" >&2
    failures=$((failures + 1))
  fi
}

expect_mismatch() {
  local name="$1" file="$2" needle="$3" out status
  set +e
  out="$("$CHECKER" "$file" 2>&1)"
  status=$?
  set -e
  if [[ "$status" -ne 1 ]]; then
    echo "FAIL: $name expected exit 1, got $status:" >&2
    echo "$out" >&2
    failures=$((failures + 1))
    return
  fi
  if ! grep -q "LAYOUT_MISMATCH" <<<"$out"; then
    echo "FAIL: $name did not report LAYOUT_MISMATCH:" >&2
    echo "$out" >&2
    failures=$((failures + 1))
    return
  fi
  if ! grep -q "$needle" <<<"$out"; then
    echo "FAIL: $name did not mention '$needle':" >&2
    echo "$out" >&2
    failures=$((failures + 1))
    return
  fi
  echo "PASS: $name rejected with a clear message"
}

expect_ok "matching layout" "$TMP/matching.json"
expect_mismatch "reordered field" "$TMP/reordered.json" "record fields must be ordered"
expect_mismatch "changed integer width" "$TMP/width.json" "unsigned 32-bit"
expect_mismatch "removed field" "$TMP/removed.json" "record fields must be ordered"

if [[ "$failures" -gt 0 ]]; then
  echo "FAIL: $failures export layout self-test case(s) failed." >&2
  exit 1
fi

echo "OK: export layout self-test passed (1 happy path, 3 failure paths)."
