#!/usr/bin/env bash
# Deploy trustbridge-contract to Stellar Testnet or Mainnet.
#
# Usage:
#   NETWORK=testnet ADMIN=G... ./scripts/deploy.sh
#   NETWORK=mainnet ADMIN=G... SOURCE=ops ./scripts/deploy.sh
#
# Environment variables:
#   NETWORK   — testnet | mainnet | futurenet (default: testnet)
#   ADMIN     — G-address of the contract admin (required)
#   SOURCE    — Stellar CLI identity name (default: default)
#   ALIAS     — Contract alias for Stellar CLI (default: trustbridge)
#   INIT      — Run initialize after deploy: true | false (default: true)
#   RPC_URL   — Futurenet RPC endpoint override (optional)
#   CONFIRM_MAINNET — Must be "yes" when NETWORK=mainnet (required)
#   WASM_HASH_STRICT — 1 verifies the WASM hash against wasm-hash.pin (default: 0)

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

NETWORK="${NETWORK:-testnet}"
ADMIN="${ADMIN:-}"
SOURCE="${SOURCE:-default}"
ALIAS="${ALIAS:-trustbridge}"
INIT="${INIT:-true}"
STELLAR="${STELLAR:-stellar}"
RPC_URL="${RPC_URL:-}"
CONFIRM_MAINNET="${CONFIRM_MAINNET:-}"
WASM_HASH_STRICT="${WASM_HASH_STRICT:-0}"

WASM_V1="target/wasm32v1-none/release/trustbridge-contract.wasm"
WASM_LEGACY="target/wasm32-unknown-unknown/release/trustbridge-contract.wasm"

case "$NETWORK" in
  testnet|futurenet|mainnet) ;;
  *)
    echo "ERROR: unknown NETWORK '${NETWORK}' (expected testnet|futurenet|mainnet)." >&2
    exit 1
    ;;
esac

if [[ "$NETWORK" == "mainnet" && "$CONFIRM_MAINNET" != "yes" ]]; then
  echo "ERROR: CONFIRM_MAINNET=yes is required for mainnet deployment to prevent accidental mainnet deploys." >&2
  exit 1
fi

if [[ -z "$ADMIN" ]]; then
  echo "ERROR: ADMIN must be set to the Stellar G-address of the contract admin."
  echo "Example: NETWORK=testnet ADMIN=GABC... ./scripts/deploy.sh"
  exit 1
fi

if [[ ! -f "$WASM_V1" && ! -f "$WASM_LEGACY" ]]; then
  echo "WASM not found. Building contract..."
  make build
fi

if [[ -f "$WASM_V1" ]]; then
  WASM="$WASM_V1"
else
  WASM="$WASM_LEGACY"
fi

if [[ ! -f "$WASM" ]]; then
  echo "ERROR: No WASM artifact found. Run 'make build' first." >&2
  exit 1
fi

if [[ "$WASM_HASH_STRICT" == "1" ]]; then
  ACTUAL_HASH="$(sha256sum "$WASM" | awk '{print $1}')"
  PINNED_HASH="$(grep -v '^#' wasm-hash.pin 2>/dev/null | grep -v '^$' | tr -d '[:space:]' || true)"
  if [[ "$PINNED_HASH" == "PLACEHOLDER" || -z "$PINNED_HASH" ]]; then
    echo "ERROR: WASM_HASH_STRICT=1 requires a real pinned hash in wasm-hash.pin." >&2
    exit 1
  elif [[ "$ACTUAL_HASH" != "$PINNED_HASH" ]]; then
    echo "ERROR: WASM hash mismatch! Expected: ${PINNED_HASH}  Actual: ${ACTUAL_HASH}" >&2
    echo "Run 'make wasm-hash-update' if this change is intentional." >&2
    exit 1
  fi
  echo "OK: WASM hash matches pin."
fi

echo "==> Deploying to ${NETWORK}"
echo "    Source account : ${SOURCE}"
echo "    Admin address  : ${ADMIN}"
echo "    WASM           : ${WASM}"

RPC_ARGS=()
if [[ -n "$RPC_URL" ]]; then
  RPC_ARGS+=(--rpc-url "$RPC_URL")
fi

CONTRACT_ID="$("$STELLAR" contract deploy \
  --wasm "$WASM" \
  --source-account "$SOURCE" \
  --network "$NETWORK" \
  "${RPC_ARGS[@]}" \
  --alias "$ALIAS")"

echo ""
echo "==> Deployed contract ID: ${CONTRACT_ID}"

if [[ "$INIT" == "true" ]]; then
  echo "==> Initializing contract with admin ${ADMIN}..."
  "$STELLAR" contract invoke \
    --id "$CONTRACT_ID" \
    --source-account "$SOURCE" \
    --network "$NETWORK" \
    "${RPC_ARGS[@]}" \
    --send=yes \
    -- initialize --admin "$ADMIN"
  echo "==> Initialization complete."
fi

mkdir -p deployments
DEPLOY_FILE="deployments/${NETWORK}.json"
cat > "$DEPLOY_FILE" <<EOF
{
  "network": "${NETWORK}",
  "contract_id": "${CONTRACT_ID}",
  "admin": "${ADMIN}",
  "alias": "${ALIAS}",
  "wasm": "${WASM}",
  "deployed_at": "$(date -u +"%Y-%m-%dT%H:%M:%SZ")"
}
EOF

echo ""
echo "Deployment record written to ${DEPLOY_FILE}"
echo ""
echo "Next steps:"
echo "  export CONTRACT_ID=${CONTRACT_ID}"
echo "  make invoke-health-probes CONTRACT_ID=\$CONTRACT_ID NETWORK=${NETWORK}"
echo "  make invoke-register GITHUB_USER=octocat STELLAR_ADDR=G... CONTRACT_ID=\$CONTRACT_ID"
