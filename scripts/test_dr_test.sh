#!/usr/bin/env bash
# Offline regression test for scripts/dr_test.sh.
#
# Uses a stub Stellar CLI so the export/validate round-trip runs with no
# network access. Verifies the happy path, mainnet refusal, export and
# validation failures, temp-file cleanup, and the pass/fail summary.

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

BIN_DIR="$TMP_DIR/bin"
mkdir -p "$BIN_DIR"
MOCK_LOG="$TMP_DIR/stellar.log"
MOCK_STELLAR="$BIN_DIR/stellar"
CONTRACT_ID="CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
ADDRESS="GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"

cat > "$MOCK_STELLAR" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail

method=""
while (($#)); do
  if [[ "$1" == "--" ]]; then
    shift
    method="${1:-}"
    break
  fi
  shift
done
printf '%s\n' "$method" >> "${MOCK_LOG:?}"

case "$method" in
  get_registered_paginated)
    if [[ "${MOCK_EXPORT_FAIL:-0}" == "1" ]]; then
      echo "mock export failure" >&2
      exit 23
    fi
    printf '{"records":[["octocat",{"stellar_address":"%s","verified":true,"registered_at":1732800000}]],"merkle_root":"00","next_cursor":null,"total":1,"has_more":false}\n' "${MOCK_ADDRESS:?}"
    ;;
  get_address)
    if [[ "${MOCK_VALIDATE_FAIL:-0}" == "1" ]]; then
      printf 'null\n'
    else
      printf '{"stellar_address":"%s","verified":true,"registered_at":1732800000}\n' "${MOCK_ADDRESS:?}"
    fi
    ;;
  *)
    echo "Unexpected mock method: $method" >&2
    exit 2
    ;;
esac
EOF
chmod +x "$MOCK_STELLAR"

export PATH="$BIN_DIR:$PATH"
export MOCK_LOG MOCK_ADDRESS="$ADDRESS"
export STELLAR=stellar

run_dr() {
  CONTRACT_ID="$CONTRACT_ID" SOURCE=admin ADMIN_SOURCE=admin \
    NETWORK="${NETWORK:-testnet}" PAGE_LIMIT="${PAGE_LIMIT:-1}" \
    EXPECTED_COUNT="${EXPECTED_COUNT:-}" \
    bash "$ROOT/scripts/dr_test.sh"
}

expect_failure() {
  local expected="$1"
  shift
  local output status=0
  output="$("$@" 2>&1)" || status=$?
  if ((status == 0)) || ! grep -qF "$expected" <<<"$output"; then
    echo "FAIL: expected failure containing '$expected'; got status $status: $output" >&2
    exit 1
  fi
}

# Mainnet is refused before any CLI call.
: > "$MOCK_LOG"
expect_failure "refuses NETWORK=mainnet" env NETWORK=mainnet bash -c "$(declare -f run_dr); run_dr"
if [[ -s "$MOCK_LOG" ]]; then
  echo "FAIL: mainnet refusal must not invoke Stellar CLI" >&2
  exit 1
fi

# Happy path: export then validate, with a clear pass summary.
: > "$MOCK_LOG"
output="$(run_dr)"
if ! grep -q "PASS: dr_test.sh export/validate round-trip succeeded" <<<"$output"; then
  echo "FAIL: happy path did not print a pass summary: $output" >&2
  exit 1
fi
if ! grep -qx "get_registered_paginated" "$MOCK_LOG" || ! grep -qx "get_address" "$MOCK_LOG"; then
  echo "FAIL: happy path did not run export then validate" >&2
  exit 1
fi

# Export failure aborts the round-trip.
: > "$MOCK_LOG"
expect_failure "ERROR:" env MOCK_EXPORT_FAIL=1 bash -c "$(declare -f run_dr); run_dr"
if grep -qx "get_address" "$MOCK_LOG"; then
  echo "FAIL: export failure must not proceed to validation" >&2
  exit 1
fi

# Validation failure aborts the round-trip.
: > "$MOCK_LOG"
expect_failure "MISSING_ONCHAIN" env MOCK_VALIDATE_FAIL=1 bash -c "$(declare -f run_dr); run_dr"

# Temp export files are cleaned up on both success and failure.
if compgen -G "${TMPDIR:-/tmp}/trustbridge-registry-export.*.json" >/dev/null; then
  echo "FAIL: dr_test.sh left temp export files behind" >&2
  exit 1
fi

echo "PASS: dr_test.sh round-trip, mainnet refusal, failure paths, and cleanup"
