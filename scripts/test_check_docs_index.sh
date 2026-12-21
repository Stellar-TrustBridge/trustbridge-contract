#!/usr/bin/env bash
# Self-test for scripts/check_docs_index.sh (Issue #1091).
#
# Runs the check against the real docs/ directory (happy path), then against
# fixture directories for three failure shapes: an unlinked doc, a missing
# index, and a docs directory with no other docs. No network access.
#
# Usage: ./scripts/test_check_docs_index.sh

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CHECK="$ROOT/scripts/check_docs_index.sh"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

# expect <status> <substring> <label> -- <args...>
expect() {
  local expected_status="$1" expected_msg="$2" label="$3"
  shift 3
  [[ "${1:-}" == "--" ]] && shift
  local output status=0
  output="$(bash "$CHECK" "$@" 2>&1)" || status=$?
  [[ "$status" == "$expected_status" ]] || fail "${label}: expected exit ${expected_status}, got ${status}: ${output}"
  grep -qF -- "$expected_msg" <<<"$output" || fail "${label}: expected '${expected_msg}', got: ${output}"
}

# ---------- happy path: the real docs index links every doc ----------
expect 0 "OK: all " "real docs/README.md" --
echo "ok - real docs/README.md links every doc"

# ---------- failure: a doc the index does not link ----------
FIXTURE="$TMP_DIR/docs"
mkdir -p "$FIXTURE"
touch "$FIXTURE/LINKED.md" "$FIXTURE/BARE.md" "$FIXTURE/SECURITY_EXTRA.md" "$FIXTURE/notes.txt"
cat > "$FIXTURE/README.md" <<'MD'
| Doc | Description |
|-----|-------------|
| [LINKED.md](./LINKED.md) | Linked with ./ |
| [BARE.md](BARE.md) | Linked without ./ |
Mentioned only in prose: SECURITY_EXTRA.md
MD
expect 1 "MISSING: SECURITY_EXTRA.md is not linked" "unlinked doc" -- "$FIXTURE"
expect 1 "FAIL: 1 doc(s) missing" "unlinked doc summary" -- "$FIXTURE"
output="$(bash "$CHECK" "$FIXTURE" 2>&1 || true)"
if grep -qE "MISSING: (LINKED|BARE|README)\.md" <<<"$output"; then
  fail "linked docs and the index itself must not be reported: $output"
fi
echo "ok - unlinked doc is reported"

# ---------- failure: index missing ----------
expect 2 "ERROR: docs index not found: $FIXTURE/NOPE.md" "missing index" -- "$FIXTURE" "$FIXTURE/NOPE.md"
echo "ok - missing index is a usage error"

# ---------- failure: no docs besides the index ----------
EMPTY="$TMP_DIR/empty"
mkdir -p "$EMPTY"
printf '# Docs\n' > "$EMPTY/README.md"
expect 2 "ERROR: no *.md files found" "empty docs dir" -- "$EMPTY"
echo "ok - docs directory without docs is a usage error"

echo "PASS: check_docs_index.sh self-test"
