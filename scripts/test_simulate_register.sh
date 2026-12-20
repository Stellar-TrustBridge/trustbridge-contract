#!/usr/bin/env bash
# Offline regression tests for simulate_register.sh.

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

BIN_DIR="$TMP_DIR/bin"
mkdir -p "$BIN_DIR"
MOCK_LOG="$TMP_DIR/stellar.log"
MOCK_STELLAR="$BIN_DIR/stellar"
VALID_CONTRACT_ID="CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
VALID_ADDR="GB3D44A6UX73M7S7N2GCRMYWOBKCQMJKWYZS224CPAWTXU25NUXFLKHO"

cat > "$MOCK_STELLAR" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >> "$MOCK_LOG"
echo "cpu_instructions: 1234"
EOF
chmod +x "$MOCK_STELLAR"

export PATH="$BIN_DIR:$PATH"
export MOCK_LOG
export STELLAR=stellar

expect_failure() {
  local expected="$1"
  shift
  local output status=0
  output="$(bash "$ROOT/scripts/simulate_register.sh" "$@" 2>&1)" || status=$?
  if ((status == 0)) || ! grep -qF "$expected" <<<"$output"; then
    echo "FAIL: expected failure containing '$expected'; got status $status: $output" >&2
    exit 1
  fi
}

# Validation failures must not invoke the Stellar CLI.
expect_failure "invalid MODE" bogus "$VALID_CONTRACT_ID" "$VALID_ADDR"
expect_failure "invalid CONTRACT_ID" baseline "not-a-contract" "$VALID_ADDR"
expect_failure "invalid STELLAR_ADDR" baseline "$VALID_CONTRACT_ID" "not-an-address"
expect_failure "refusing NETWORK=mainnet" baseline "$VALID_CONTRACT_ID" "$VALID_ADDR" mainnet
expect_failure "refusing NETWORK=public" baseline "$VALID_CONTRACT_ID" "$VALID_ADDR" public
expect_failure "too many positional arguments" baseline "$VALID_CONTRACT_ID" "$VALID_ADDR" testnet admin extra
if [[ -s "$MOCK_LOG" ]]; then
  echo "FAIL: validation failures must not invoke Stellar CLI" >&2
  exit 1
fi

# Baseline simulation uses --send=no and the short username.
: > "$MOCK_LOG"
bash "$ROOT/scripts/simulate_register.sh" baseline "$VALID_CONTRACT_ID" "$VALID_ADDR" testnet admin >/dev/null
if ! grep -q -- "--send=no" "$MOCK_LOG" || grep -q -- "--send=yes" "$MOCK_LOG"; then
  echo "FAIL: baseline simulation must use --send=no" >&2
  exit 1
fi
if ! grep -q -- "--github-username octocat" "$MOCK_LOG"; then
  echo "FAIL: baseline simulation must use the short username" >&2
  exit 1
fi

# Max-length simulation uses a 39-character username.
: > "$MOCK_LOG"
bash "$ROOT/scripts/simulate_register.sh" max "$VALID_CONTRACT_ID" "$VALID_ADDR" testnet admin >/dev/null
if ! grep -qE -- "--github-username a{39}( |$)" "$MOCK_LOG"; then
  echo "FAIL: max simulation must use a 39-character username" >&2
  exit 1
fi

# Compare runs both and writes the results file.
: > "$MOCK_LOG"
RESULTS_FILE="$TMP_DIR/results.txt" bash "$ROOT/scripts/simulate_register.sh" compare "$VALID_CONTRACT_ID" "$VALID_ADDR" testnet admin >/dev/null
if [[ "$(wc -l < "$MOCK_LOG")" -ne 2 ]] || ! grep -q "baseline" "$TMP_DIR/results.txt" \
  || ! grep -q "max" "$TMP_DIR/results.txt"; then
  echo "FAIL: compare must run both simulations and write results" >&2
  exit 1
fi

# Mainnet is allowed only with explicit acknowledgement.
: > "$MOCK_LOG"
bash "$ROOT/scripts/simulate_register.sh" baseline "$VALID_CONTRACT_ID" "$VALID_ADDR" mainnet admin --i-understand-mainnet >/dev/null
if ! grep -q -- "--network mainnet" "$MOCK_LOG"; then
  echo "FAIL: acknowledged mainnet simulation did not run" >&2
  exit 1
fi

echo "PASS: simulate_register.sh validation, mainnet guard, and --send=no simulation"
