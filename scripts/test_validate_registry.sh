#!/usr/bin/env bash
# Offline regression tests for scripts/validate_registry.sh (Issue #1047).
#
# Uses a stub `stellar` binary on PATH so no network, signer, or real contract
# is required. Covers the happy path, changed address, missing username,
# extra on-chain record, malformed JSON, and the usage/config error paths,
# asserting exact exit codes and messages for each case.

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

BIN_DIR="$TMP_DIR/bin"
mkdir -p "$BIN_DIR"
MOCK_LOG="$TMP_DIR/stellar.log"
MOCK_STELLAR="$BIN_DIR/stellar"
VALID_CONTRACT_ID="CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"

# Synthetic, non-sensitive addresses (all-zero payloads) so no real account
# address ever appears in fixtures or test output.
ADDR_A="GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF"
ADDR_B="GBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB"

cat > "$MOCK_STELLAR" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail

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

case "$method" in
  get_address)
    case "$username" in
      alice)
        printf '{"stellar_address":"%s","registered_at":1732800000,"verified":true}\n' "$MOCK_ADDR_A"
        ;;
      bob)
        printf '{"stellar_address":"%s","registered_at":1732800001,"verified":false}\n' "$MOCK_ADDR_B"
        ;;
      *)
        printf 'null\n'
        ;;
    esac
    ;;
  get_registered_paginated)
    printf '{"records":[["alice",{"stellar_address":"%s","registered_at":1732800000,"verified":true}],["bob",{"stellar_address":"%s","registered_at":1732800001,"verified":false}],["carol",{"stellar_address":"%s","registered_at":1732800002,"verified":true}]],"next_cursor":null,"total":3,"has_more":false}\n' \
      "$MOCK_ADDR_A" "$MOCK_ADDR_B" "$MOCK_ADDR_A"
    ;;
  get_stats)
    printf '{"total":2,"verified":1}\n'
    ;;
  *)
    echo "Unexpected mock method: $method" >&2
    exit 2
    ;;
esac
EOF
chmod +x "$MOCK_STELLAR"

export PATH="$BIN_DIR:$PATH"
export MOCK_LOG MOCK_ADDR_A="$ADDR_A" MOCK_ADDR_B="$ADDR_B"
export STELLAR=stellar

# Fixture exports -----------------------------------------------------------

write_export() {
  local path="$1" records="$2"
  cat > "$path" <<JSON
{
  "schema_version": 1,
  "contract_id": "${VALID_CONTRACT_ID}",
  "network": "testnet",
  "exported_at": "2024-11-28T00:00:00Z",
  "count": 2,
  "records": ${records}
}
JSON
}

HAPPY_RECORDS='[
    {"github_username":"alice","stellar_address":"'"$ADDR_A"'","verified":true,"registered_at":1732800000},
    {"github_username":"bob","stellar_address":"'"$ADDR_B"'","verified":false,"registered_at":1732800001}
  ]'
HAPPY_EXPORT="$TMP_DIR/happy.json"
write_export "$HAPPY_EXPORT" "$HAPPY_RECORDS"

ADDRESS_EXPORT="$TMP_DIR/address-mismatch.json"
write_export "$ADDRESS_EXPORT" '[
    {"github_username":"alice","stellar_address":"'"$ADDR_B"'","verified":true,"registered_at":1732800000},
    {"github_username":"bob","stellar_address":"'"$ADDR_B"'","verified":false,"registered_at":1732800001}
  ]'

MISSING_EXPORT="$TMP_DIR/missing-onchain.json"
write_export "$MISSING_EXPORT" '[
    {"github_username":"alice","stellar_address":"'"$ADDR_A"'","verified":true,"registered_at":1732800000},
    {"github_username":"ghost","stellar_address":"'"$ADDR_B"'","verified":false,"registered_at":1732800001}
  ]'

EXTRA_EXPORT="$TMP_DIR/extra-onchain.json"
write_export "$EXTRA_EXPORT" '[
    {"github_username":"alice","stellar_address":"'"$ADDR_A"'","verified":true,"registered_at":1732800000}
  ]'

MALFORMED_EXPORT="$TMP_DIR/malformed.json"
printf '{"records": [ {"github_username": "alice", }\n' > "$MALFORMED_EXPORT"

SCHEMA_EXPORT="$TMP_DIR/schema.json"
printf '{"schema_version": 1, "count": 0}\n' > "$SCHEMA_EXPORT"

# Helpers -------------------------------------------------------------------

run_validate() {
  CONTRACT_ID="${CONTRACT_ID-$VALID_CONTRACT_ID}" \
    NETWORK=testnet \
    SOURCE=default \
    ADMIN_SOURCE="${ADMIN_SOURCE-}" \
    bash "$ROOT/scripts/validate_registry.sh" "$@"
}

# expect_exit <expected-status> <expected-substring> <label> -- <args...>
expect_exit() {
  local expected_status="$1" expected_msg="$2" label="$3"
  shift 3
  [[ "${1:-}" == "--" ]] && shift
  local output status=0
  output="$(run_validate "$@" 2>&1)" || status=$?
  if [[ "$status" != "$expected_status" ]]; then
    echo "FAIL: ${label}: expected exit ${expected_status}, got ${status}: ${output}" >&2
    exit 1
  fi
  if ! grep -qF -- "$expected_msg" <<<"$output"; then
    echo "FAIL: ${label}: expected message '${expected_msg}', got: ${output}" >&2
    exit 1
  fi
}

# ---------- usage / configuration errors (exit 2, no CLI calls) ----------
: > "$MOCK_LOG"
expect_exit 2 "Usage: CONTRACT_ID=C... NETWORK=testnet" "missing export arg" --
expect_exit 2 "ERROR: CONTRACT_ID must be set" "missing CONTRACT_ID" -- "$HAPPY_EXPORT"
CONTRACT_ID="" expect_exit 2 "ERROR: CONTRACT_ID must be set" "empty CONTRACT_ID" -- "$HAPPY_EXPORT"
expect_exit 2 "ERROR: export file not found: $TMP_DIR/nope.json" "missing export file" -- "$TMP_DIR/nope.json"
expect_exit 2 "ERROR: $MALFORMED_EXPORT is not valid JSON." "malformed JSON" -- "$MALFORMED_EXPORT"
expect_exit 2 "does not match the export schema" "schema mismatch" -- "$SCHEMA_EXPORT"
if [[ -s "$MOCK_LOG" ]]; then
  echo "FAIL: usage/config errors must not invoke Stellar CLI" >&2
  exit 1
fi

# ---------- happy path (exit 0) ----------
: > "$MOCK_LOG"
expect_exit 0 "OK: export matches live registry (2 record(s) checked)." "happy path" -- "$HAPPY_EXPORT"

# ---------- changed address (exit 1) ----------
: > "$MOCK_LOG"
expect_exit 1 "ADDRESS_MISMATCH   alice  export=${ADDR_B} onchain=${ADDR_A}" "address mismatch" -- "$ADDRESS_EXPORT"
expect_exit 1 "FOUND 1 mismatch(es). Review before using this export for a restore." "address mismatch summary" -- "$ADDRESS_EXPORT"

# ---------- missing username on-chain (exit 1) ----------
: > "$MOCK_LOG"
expect_exit 1 "MISSING_ONCHAIN    ghost  (export has ${ADDR_B}, verified=false)" "missing on-chain" -- "$MISSING_EXPORT"
expect_exit 1 "FOUND 1 mismatch(es). Review before using this export for a restore." "missing on-chain summary" -- "$MISSING_EXPORT"

# ---------- verified flag drift (exit 1) ----------
VERIFIED_EXPORT="$TMP_DIR/verified-mismatch.json"
write_export "$VERIFIED_EXPORT" '[
    {"github_username":"alice","stellar_address":"'"$ADDR_A"'","verified":false,"registered_at":1732800000},
    {"github_username":"bob","stellar_address":"'"$ADDR_B"'","verified":false,"registered_at":1732800001}
  ]'
: > "$MOCK_LOG"
expect_exit 1 "VERIFIED_MISMATCH  alice  export=false onchain=true" "verified mismatch" -- "$VERIFIED_EXPORT"

# ---------- extra on-chain record (exit 1, ADMIN_SOURCE only) ----------
: > "$MOCK_LOG"
ADMIN_SOURCE=admin expect_exit 1 "MISSING_FROM_EXPORT bob" "extra on-chain record" -- "$EXTRA_EXPORT"
ADMIN_SOURCE=admin expect_exit 1 "FOUND 1 mismatch(es). Review before using this export for a restore." "extra on-chain summary" -- "$EXTRA_EXPORT"

# Without ADMIN_SOURCE the on-chain-only diff is skipped and the export matches.
: > "$MOCK_LOG"
expect_exit 0 "OK: export matches live registry (1 record(s) checked)." "extra on-chain skipped without ADMIN_SOURCE" -- "$EXTRA_EXPORT"

echo "PASS: validate_registry.sh offline tests"
