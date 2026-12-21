#!/usr/bin/env bash
# Offline regression tests for bulk_revoke.sh.

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

BIN_DIR="$TMP_DIR/bin"
mkdir -p "$BIN_DIR"
MOCK_LOG="$TMP_DIR/stellar.log"
MOCK_STELLAR="$BIN_DIR/stellar"
VALID_CONTRACT_ID="CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
CALLER_ADDRESS="GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"

cat > "$MOCK_STELLAR" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail

if [[ "${1:-}" == "keys" && "${2:-}" == "address" ]]; then
  printf '%s\n' "$MOCK_CALLER"
  exit 0
fi

method=""
username=""
while (($#)); do
  if [[ "$1" == "--github-username" && $# -gt 1 ]]; then
    shift
    username="$1"
  fi
  if [[ "$1" == "--" ]]; then
    shift
    method="${1:-}"
    break
  fi
  shift
done
printf '%s %s\n' "$method" "$username" >> "$MOCK_LOG"

if [[ -n "${MOCK_FAIL_USERNAME:-}" && "$username" == "$MOCK_FAIL_USERNAME" ]]; then
  echo "Error(Contract, #8)" >&2
  exit 1
fi
EOF
chmod +x "$MOCK_STELLAR"

export PATH="$BIN_DIR:$PATH"
export MOCK_LOG MOCK_CALLER="$CALLER_ADDRESS"
export STELLAR=stellar

run_bulk() {
  bash "$ROOT/scripts/bulk_revoke.sh" \
    --contract "$VALID_CONTRACT_ID" \
    --source admin \
    --network testnet \
    "$@"
}

expect_failure() {
  local expected="$1"
  shift
  local output status=0
  output="$(run_bulk "$@" 2>&1)" || status=$?
  if ((status == 0)) || ! grep -qF "$expected" <<<"$output"; then
    echo "FAIL: expected failure containing '$expected'; got status $status: $output" >&2
    exit 1
  fi
}

# Validation failures must not invoke the Stellar CLI.
expect_failure "--file is required"
expect_failure "file not found" --file "$TMP_DIR/missing.txt"
if [[ -s "$MOCK_LOG" ]]; then
  echo "FAIL: validation failures must not invoke Stellar CLI" >&2
  exit 1
fi

# Happy path: blank lines and comments are skipped, each username is revoked.
LIST="$TMP_DIR/usernames.txt"
printf '# comment line\n\nalice\n  \n# another comment\nbob\n' > "$LIST"
: > "$MOCK_LOG"
AUDIT="$TMP_DIR/audit.log"
output="$(run_bulk --file "$LIST" --audit-log "$AUDIT")"
if ! grep -q "Total:    2" <<<"$output" \
  || ! grep -q "Success:  2" <<<"$output" \
  || ! grep -q "Failed:   0" <<<"$output"; then
  echo "FAIL: happy path summary unexpected: $output" >&2
  exit 1
fi
if [[ "$(wc -l < "$MOCK_LOG")" -ne 2 ]] \
  || ! grep -qx "revoke_verification alice" "$MOCK_LOG" \
  || ! grep -qx "revoke_verification bob" "$MOCK_LOG"; then
  echo "FAIL: happy path did not revoke exactly the non-comment usernames" >&2
  exit 1
fi
if [[ "$(grep -c '"result":"ok"' "$AUDIT")" -ne 2 ]]; then
  echo "FAIL: audit log did not record two ok entries" >&2
  exit 1
fi

# Dry-run submits no transactions and records dry-run audit entries.
: > "$MOCK_LOG"
DRY_AUDIT="$TMP_DIR/dry-audit.log"
output="$(run_bulk --file "$LIST" --dry-run --audit-log "$DRY_AUDIT")"
if ! grep -q "Dry-run:  2" <<<"$output"; then
  echo "FAIL: dry-run summary unexpected: $output" >&2
  exit 1
fi
if [[ -s "$MOCK_LOG" ]]; then
  echo "FAIL: dry-run must not invoke contract invoke" >&2
  exit 1
fi
if [[ "$(grep -c '"result":"dry-run"' "$DRY_AUDIT")" -ne 2 ]]; then
  echo "FAIL: dry-run audit log did not record two dry-run entries" >&2
  exit 1
fi

# A CLI failure mid-file stops the batch by default and exits non-zero.
FAIL_LIST="$TMP_DIR/fail.txt"
printf 'alice\nbaduser\nbob\n' > "$FAIL_LIST"
: > "$MOCK_LOG"
MOCK_FAIL_USERNAME=baduser
export MOCK_FAIL_USERNAME
expect_failure "Stopping batch on first error" --file "$FAIL_LIST"
if grep -qx "revoke_verification bob" "$MOCK_LOG"; then
  echo "FAIL: default mode must stop after the first error" >&2
  exit 1
fi

# --continue-on-error processes the remaining usernames but still exits non-zero.
: > "$MOCK_LOG"
expect_failure "Failed:   1" --file "$FAIL_LIST" --continue-on-error
if ! grep -qx "revoke_verification bob" "$MOCK_LOG"; then
  echo "FAIL: --continue-on-error must process remaining usernames" >&2
  exit 1
fi
unset MOCK_FAIL_USERNAME

# Mainnet without --yes aborts before any transaction.
: > "$MOCK_LOG"
output="$(printf 'no\n' | bash "$ROOT/scripts/bulk_revoke.sh" \
  --contract "$VALID_CONTRACT_ID" --source admin --network mainnet \
  --file "$LIST" 2>&1)" && status=0 || status=$?
if ((status == 0)) || ! grep -qF "Aborted." <<<"$output"; then
  echo "FAIL: mainnet without confirmation must abort: $output" >&2
  exit 1
fi
if [[ -s "$MOCK_LOG" ]]; then
  echo "FAIL: aborted mainnet run must not invoke contract invoke" >&2
  exit 1
fi

echo "PASS: bulk_revoke.sh validation, happy path, dry-run, error handling, and mainnet guard"
