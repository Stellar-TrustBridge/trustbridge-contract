#!/usr/bin/env bash
# Offline regression test for scripts/demo_e2e.sh.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT
MOCK_LOG="$TMP_DIR/stellar-calls.log"
MOCK_STELLAR="$TMP_DIR/mock-stellar.sh"
cat > "$MOCK_STELLAR" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
echo "$*" >> "${MOCK_LOG:?}"
if [[ -n "${FAIL_ON:-}" && "$*" == *"${FAIL_ON}"* ]]; then
  echo "mock Stellar failure" >&2
  exit 23
fi
echo '{}'
EOF
chmod +x "$MOCK_STELLAR"

: > "$MOCK_LOG"
out="$(
  MOCK_LOG="$MOCK_LOG" CONTRACT_ID=CDEMO SOURCE=demo ADMIN=GADMIN E2E_STELLAR_ADDR=GUSER \
  NETWORK=testnet STELLAR="$MOCK_STELLAR" ./scripts/demo_e2e.sh
)"
grep -q "E2E demo completed" <<<"$out"
grep -q -- "-- register" "$MOCK_LOG"
grep -q -- "-- get_address" "$MOCK_LOG"
grep -q -- "-- verify" "$MOCK_LOG"
grep -q -- "-- get_public_paginated" "$MOCK_LOG"

if CONTRACT_ID= NETWORK=testnet STELLAR="$MOCK_STELLAR" \
  ./scripts/demo_e2e.sh >/dev/null 2>&1; then
  echo "FAIL: missing CONTRACT_ID should fail" >&2
  exit 1
fi

if CONTRACT_ID=CDEMO SOURCE=demo ADMIN=GADMIN E2E_STELLAR_ADDR=GUSER \
  NETWORK=mainnet STELLAR="$MOCK_STELLAR" ./scripts/demo_e2e.sh >/dev/null 2>&1; then
  echo "FAIL: mainnet must be refused" >&2
  exit 1
fi

: > "$MOCK_LOG"
if CONTRACT_ID=CDEMO SOURCE=demo ADMIN=GADMIN E2E_STELLAR_ADDR=GUSER \
  NETWORK=testnet STELLAR="$MOCK_STELLAR" MOCK_LOG="$MOCK_LOG" FAIL_ON="get_address" \
  ./scripts/demo_e2e.sh >/dev/null 2>&1; then
  echo "FAIL: Stellar lookup failure should abort the demo" >&2
  exit 1
fi
grep -q -- "-- get_address" "$MOCK_LOG"

echo "PASS: demo_e2e.sh happy path, required-input failure, mainnet refusal, and lookup failure"
