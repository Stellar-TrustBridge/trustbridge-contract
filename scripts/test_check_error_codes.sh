#!/usr/bin/env bash
# Self-tests for scripts/check_error_codes.sh drift detection (Issue #1086).
#
# Runs the checker against temporary copies of the four sources it compares
# (src/error.rs, abi/contract_error_codes.golden, docs/ABI.md, plus the
# checker itself, which resolves its root from its own location) and asserts
# exit codes and messages for:
#
#   1. a clean tree                      -> exit 0, OK summary
#   2. a renumbered variant              -> exit 1, golden/docs/from_code drift
#   3. a variant missing from the golden -> exit 1, golden drift
#   4. a docs/ABI.md row missing         -> exit 1, docs table drift
#   5. a duplicate discriminant          -> exit 1, duplicate message
#   6. an unparseable enum               -> exit 1, "could not parse" message
#
# The real tree is never modified. Local only; not wired into CI.
#
# Usage: bash scripts/test_check_error_codes.sh   (or: make error-codes-test)

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

FAILED=0
PASSED=0
fail() { printf 'test_check_error_codes: FAIL: %s\n' "$1" >&2; FAILED=1; }

# Last variant in the enum; mutations target it so they never collide with the
# `from_code` arms or the doc tables of other variants.
LAST_LINE="$(awk '
  /pub enum ContractError \{/ { inside = 1; next }
  inside && /^\}/             { inside = 0 }
  inside && /^[[:space:]]+[A-Za-z][A-Za-z0-9]* = [0-9]+,$/ { last = $0 }
  END { print last }
' src/error.rs)"
LAST_NAME="$(sed -E 's/^[[:space:]]+([A-Za-z0-9]+) = ([0-9]+),$/\1/' <<<"$LAST_LINE")"
LAST_CODE="$(sed -E 's/^[[:space:]]+([A-Za-z0-9]+) = ([0-9]+),$/\2/' <<<"$LAST_LINE")"
PREV_CODE=$((LAST_CODE - 1))
NEXT_CODE=$((LAST_CODE + 1))

if [[ -z "$LAST_NAME" || -z "$LAST_CODE" ]]; then
  printf 'test_check_error_codes: could not find the last ContractError variant in src/error.rs\n' >&2
  exit 1
fi

# make_tree <name>: copy the checker and its inputs into $TMP/<name>.
make_tree() {
  local dir="$TMP/$1"
  mkdir -p "$dir/scripts" "$dir/src" "$dir/abi" "$dir/docs"
  cp scripts/check_error_codes.sh "$dir/scripts/"
  cp src/error.rs "$dir/src/"
  cp abi/contract_error_codes.golden "$dir/abi/"
  cp docs/ABI.md "$dir/docs/"
  echo "$dir"
}

# edit <file> <sed-expression>: portable in-place sed (GNU and BSD).
edit() {
  sed -E "$2" "$1" > "$1.new"
  if cmp -s "$1" "$1.new"; then
    printf 'test_check_error_codes: mutation %q did not change %s\n' "$2" "$1" >&2
    exit 1
  fi
  mv "$1.new" "$1"
}

# run_case <name> <dir> <expected-exit>: run the checker, assert the exit code,
# and set OUT to the path of the captured combined output. Not run in a
# subshell, so a failure recorded here is not lost.
run_case() {
  local name="$1" dir="$2" expected="$3" rc=0
  OUT="$TMP/$name.out"
  bash "$dir/scripts/check_error_codes.sh" > "$OUT" 2>&1 || rc=$?
  if [[ "$rc" -ne "$expected" ]]; then
    fail "$name: expected exit $expected, got $rc"
    sed 's/^/  /' "$OUT" >&2
  else
    PASSED=$((PASSED + 1))
  fi
}

# expect <name> <out-file> <fixed-string>
expect() {
  if grep -qF -- "$3" "$2"; then
    PASSED=$((PASSED + 1))
  else
    fail "$1: missing expected output: $3"
    sed 's/^/  /' "$2" >&2
  fi
}

# reject <name> <out-file> <fixed-string>
reject() {
  if grep -qF -- "$3" "$2"; then
    fail "$1: unexpected output: $3"
    sed 's/^/  /' "$2" >&2
  else
    PASSED=$((PASSED + 1))
  fi
}

FAILED_FOOTER='error-codes: FAILED — see above.'

# ── 1. Clean tree ───────────────────────────────────────────────────────────
DIR="$(make_tree clean)"
run_case clean "$DIR" 0
expect clean "$OUT" 'error-codes: OK — '
expect clean "$OUT" 'discriminants agree across enum, from_code, abi/contract_error_codes.golden, and docs/ABI.md'
reject clean "$OUT" "$FAILED_FOOTER"

# ── 2. Renumbered variant (enum only) ───────────────────────────────────────
DIR="$(make_tree renumbered)"
edit "$DIR/src/error.rs" "s/^([[:space:]]+)$LAST_NAME = $LAST_CODE,\$/\\1$LAST_NAME = $NEXT_CODE,/"
run_case renumbered "$DIR" 1
expect renumbered "$OUT" 'error-codes: the ContractError enum and from_code disagree (- enum, + from_code):'
expect renumbered "$OUT" 'error-codes: abi/contract_error_codes.golden does not match the enum (- enum, + golden):'
expect renumbered "$OUT" "  -$NEXT_CODE $LAST_NAME"
expect renumbered "$OUT" "  +$LAST_CODE $LAST_NAME"
expect renumbered "$OUT" 'Never renumber.'
expect renumbered "$OUT" 'error-codes: the ContractError table in docs/ABI.md does not match the enum (- enum, + docs):'
expect renumbered "$OUT" "$FAILED_FOOTER"

# ── 3. Variant missing from the golden ──────────────────────────────────────
DIR="$(make_tree golden_missing)"
edit "$DIR/abi/contract_error_codes.golden" "/^$LAST_CODE $LAST_NAME\$/d"
run_case golden_missing "$DIR" 1
expect golden_missing "$OUT" 'error-codes: abi/contract_error_codes.golden does not match the enum (- enum, + golden):'
expect golden_missing "$OUT" "  -$LAST_CODE $LAST_NAME"
expect golden_missing "$OUT" 'error-codes: if you ADDED a variant, append it to abi/contract_error_codes.golden. Never renumber.'
reject golden_missing "$OUT" 'docs/ABI.md does not match the enum'
reject golden_missing "$OUT" 'from_code disagree'
expect golden_missing "$OUT" "$FAILED_FOOTER"

# ── 4. docs/ABI.md row missing ──────────────────────────────────────────────
DIR="$(make_tree doc_row_missing)"
edit "$DIR/docs/ABI.md" "/^\\| *$LAST_CODE *\\| *\`$LAST_NAME\` *\\|/d"
run_case doc_row_missing "$DIR" 1
expect doc_row_missing "$OUT" 'error-codes: the ContractError table in docs/ABI.md does not match the enum (- enum, + docs):'
expect doc_row_missing "$OUT" "  -$LAST_CODE $LAST_NAME"
reject doc_row_missing "$OUT" 'abi/contract_error_codes.golden does not match the enum'
expect doc_row_missing "$OUT" "$FAILED_FOOTER"

# ── 5. Duplicate discriminant ───────────────────────────────────────────────
DIR="$(make_tree duplicate)"
edit "$DIR/src/error.rs" "s/^([[:space:]]+)$LAST_NAME = $LAST_CODE,\$/\\1$LAST_NAME = $PREV_CODE,/"
run_case duplicate "$DIR" 1
expect duplicate "$OUT" "error-codes: duplicate discriminants in src/error.rs: $PREV_CODE"
expect duplicate "$OUT" "$FAILED_FOOTER"

# ── 6. Unparseable enum (moved/renamed) ─────────────────────────────────────
DIR="$(make_tree unparseable)"
edit "$DIR/src/error.rs" 's/pub enum ContractError \{/pub enum RenamedError {/'
run_case unparseable "$DIR" 1
expect unparseable "$OUT" 'error-codes: could not parse any variants out of src/error.rs — has the enum moved?'

if (( FAILED )); then
  printf 'test_check_error_codes: FAILED\n' >&2
  exit 1
fi

printf 'test_check_error_codes: OK — 6 cases, %d assertions passed\n' "$PASSED"
