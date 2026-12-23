#!/usr/bin/env bash
# Self-test for scripts/check_scripts_readme.sh (Issue #1089).
#
# Runs the check against the real scripts/ directory (happy path), then
# against fixture directories for three failure shapes: an unlisted script,
# a missing README, and an empty scripts directory. No network access.
#
# Usage: ./scripts/test_check_scripts_readme.sh

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CHECK="$ROOT/scripts/check_scripts_readme.sh"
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

# ---------- happy path: the real README lists every script ----------
expect 0 "OK: all " "real scripts/README.md" --
echo "ok - real scripts/README.md lists every script"

# ---------- failure: a script that the README does not mention ----------
FIXTURE="$TMP_DIR/scripts"
mkdir -p "$FIXTURE"
touch "$FIXTURE/listed.sh" "$FIXTURE/listed_tool.py" "$FIXTURE/unlisted.sh" "$FIXTURE/listed.sh.orig"
cat > "$FIXTURE/README.md" <<'MD'
| Script | Purpose |
|---|---|
| `listed.sh` | Documented. |
| `listed_tool.py --flag` | Documented with a flag. |
| `prefix_unlisted.sh` | Mentions a different script whose name ends the same way. |
MD
expect 1 "MISSING: unlisted.sh is not listed" "unlisted script" -- "$FIXTURE"
expect 1 "FAIL: 1 script(s) missing" "unlisted script summary" -- "$FIXTURE"
output="$(bash "$CHECK" "$FIXTURE" 2>&1 || true)"
if grep -qE "MISSING: listed(\.sh|_tool\.py) " <<<"$output"; then
  fail "listed scripts must not be reported: $output"
fi
echo "ok - unlisted script is reported"

# ---------- failure: README missing ----------
expect 2 "ERROR: README not found: $FIXTURE/NOPE.md" "missing README" -- "$FIXTURE" "$FIXTURE/NOPE.md"
echo "ok - missing README is a usage error"

# ---------- failure: no scripts in the directory ----------
EMPTY="$TMP_DIR/empty"
mkdir -p "$EMPTY"
printf '# empty\n' > "$EMPTY/README.md"
expect 2 "ERROR: no *.sh or *.py scripts found" "empty scripts dir" -- "$EMPTY"
echo "ok - empty scripts directory is a usage error"

echo "PASS: check_scripts_readme.sh self-test"
