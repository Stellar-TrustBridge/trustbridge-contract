#!/usr/bin/env bash
# Offline regression tests for scripts/deploy.sh network guards and argument handling (Issue #1048).
#
# Exercises:
#   1. Unknown NETWORK is rejected before any network call.
#   2. NETWORK=mainnet requires CONFIRM_MAINNET=yes.
#   3. Missing ADMIN fails before any network call.
#   4. Missing WASM fails before any network call.
#   5. WASM_HASH_STRICT=1 verifies the WASM hash against wasm-hash.pin.
#   6. Happy path prints the deployed contract ID.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

TMP_DIR="$(mktemp -d)"
cleanup() {
  rm -rf "$TMP_DIR"
}
trap cleanup EXIT

ADMIN_ADDR="GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF"
CONTRACT_ID="CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD2M2"

WORK="$TMP_DIR/work"
mkdir -p "$WORK/scripts" "$WORK/target/wasm32v1-none/release"
cp scripts/deploy.sh "$WORK/scripts/"
chmod +x "$WORK/scripts/deploy.sh"
WASM="$WORK/target/wasm32v1-none/release/trustbridge-contract.wasm"
printf 'mock-soroban-wasm-bytecode-v1\n' > "$WASM"
WASM_HASH="$(sha256sum "$WASM" | awk '{print $1}')"

MOCK_LOG="$TMP_DIR/stellar-calls.log"
MOCK_STELLAR="$TMP_DIR/mock-stellar.sh"
cat > "$MOCK_STELLAR" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
echo "$*" >> "${MOCK_LOG:?}"
if [[ "$*" == *"contract deploy"* ]]; then
  echo "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD2M2"
  exit 0
fi
exit 0
EOF
chmod +x "$MOCK_STELLAR"

run_deploy() {
  (cd "$WORK" && MOCK_LOG="$MOCK_LOG" STELLAR="$MOCK_STELLAR" "$@" ./scripts/deploy.sh)
}

expect_failure() {
  local label="$1"
  local expected="$2"
  shift 2
  local out
  if out="$(run_deploy "$@" 2>&1)"; then
    echo "FAIL: ${label} should have failed non-zero" >&2
    exit 1
  fi
  if ! grep -q "$expected" <<<"$out"; then
    echo "FAIL: ${label} unexpected error: ${out}" >&2
    exit 1
  fi
}

# 1. Unknown network is rejected before any network call
: > "$MOCK_LOG"
expect_failure "unknown NETWORK" "unknown NETWORK" NETWORK=bogus ADMIN="$ADMIN_ADDR"
if [[ -s "$MOCK_LOG" ]]; then
  echo "FAIL: unknown NETWORK must not call stellar (log: $(cat "$MOCK_LOG"))" >&2
  exit 1
fi

# 2. Mainnet requires CONFIRM_MAINNET=yes
: > "$MOCK_LOG"
expect_failure "mainnet without confirmation" "CONFIRM_MAINNET=yes is required" \
  NETWORK=mainnet ADMIN="$ADMIN_ADDR"
if [[ -s "$MOCK_LOG" ]]; then
  echo "FAIL: unconfirmed mainnet must not call stellar (log: $(cat "$MOCK_LOG"))" >&2
  exit 1
fi

# 3. Missing ADMIN fails before any network call
: > "$MOCK_LOG"
expect_failure "missing ADMIN" "ADMIN must be set" NETWORK=testnet ADMIN=""
if [[ -s "$MOCK_LOG" ]]; then
  echo "FAIL: missing ADMIN must not call stellar (log: $(cat "$MOCK_LOG"))" >&2
  exit 1
fi

# 4. Missing WASM fails before any network call
rm -f "$WASM"
: > "$MOCK_LOG"
expect_failure "missing WASM" "No WASM artifact found" NETWORK=testnet ADMIN="$ADMIN_ADDR"
if [[ -s "$MOCK_LOG" ]]; then
  echo "FAIL: missing WASM must not call stellar (log: $(cat "$MOCK_LOG"))" >&2
  exit 1
fi
printf 'mock-soroban-wasm-bytecode-v1\n' > "$WASM"

# 5. WASM_HASH_STRICT=1 checks the hash against wasm-hash.pin
printf '# Pinned release hash\n%s\n' "$WASM_HASH" > "$WORK/wasm-hash.pin"
: > "$MOCK_LOG"
strict_out="$(run_deploy NETWORK=testnet ADMIN="$ADMIN_ADDR" WASM_HASH_STRICT=1)"
if ! grep -q "OK: WASM hash matches pin." <<<"$strict_out"; then
  echo "FAIL: strict mode with matching pin must report OK" >&2
  exit 1
fi

printf '# Pinned release hash\n%s\n' "0000000000000000000000000000000000000000000000000000000000000000" > "$WORK/wasm-hash.pin"
: > "$MOCK_LOG"
expect_failure "strict hash mismatch" "WASM hash mismatch" \
  NETWORK=testnet ADMIN="$ADMIN_ADDR" WASM_HASH_STRICT=1
if [[ -s "$MOCK_LOG" ]]; then
  echo "FAIL: hash mismatch must not call stellar (log: $(cat "$MOCK_LOG"))" >&2
  exit 1
fi

printf '# Placeholder\nPLACEHOLDER\n' > "$WORK/wasm-hash.pin"
: > "$MOCK_LOG"
expect_failure "strict placeholder pin" "requires a real pinned hash" \
  NETWORK=testnet ADMIN="$ADMIN_ADDR" WASM_HASH_STRICT=1
if [[ -s "$MOCK_LOG" ]]; then
  echo "FAIL: placeholder pin must not call stellar (log: $(cat "$MOCK_LOG"))" >&2
  exit 1
fi

# 6. Happy path prints the deployed contract ID
printf '# Pinned release hash\n%s\n' "$WASM_HASH" > "$WORK/wasm-hash.pin"
: > "$MOCK_LOG"
ok_out="$(run_deploy NETWORK=testnet ADMIN="$ADMIN_ADDR" WASM_HASH_STRICT=1)"
if ! grep -q "Deployed contract ID: ${CONTRACT_ID}" <<<"$ok_out"; then
  echo "FAIL: happy path must print the contract ID (out: ${ok_out})" >&2
  exit 1
fi
if ! grep -q "contract deploy" "$MOCK_LOG"; then
  echo "FAIL: happy path must call stellar contract deploy" >&2
  exit 1
fi

echo "PASS: deploy.sh network guards, argument handling, strict WASM pin, and contract ID output"
