#!/usr/bin/env bash
# Simulates contract pause, verifies blocked writes, unpauses, and verifies allowed writes.

set -euo pipefail

usage() {
  echo "Usage: $0 <CONTRACT_ID> [NETWORK] [SOURCE] [--i-understand-mainnet]" >&2
}

POSITIONAL=()
MAINNET_ACKNOWLEDGED=0
while (($#)); do
  case "$1" in
    --i-understand-mainnet)
      MAINNET_ACKNOWLEDGED=1
      ;;
    --*)
      echo "ERROR: unknown option." >&2
      usage
      exit 2
      ;;
    *)
      POSITIONAL+=("$1")
      ;;
  esac
  shift
done

if ((${#POSITIONAL[@]} == 0)); then
  echo "ERROR: CONTRACT_ID is required." >&2
  usage
  exit 2
fi
if ((${#POSITIONAL[@]} > 3)); then
  echo "ERROR: too many positional arguments." >&2
  usage
  exit 2
fi

CONTRACT_ID=${POSITIONAL[0]}
NETWORK=${POSITIONAL[1]:-testnet}
SOURCE=${POSITIONAL[2]:-default}

if [[ ! "$CONTRACT_ID" =~ ^C[A-Z2-7]{55}$ ]]; then
  echo "ERROR: invalid CONTRACT_ID; expected C followed by 55 base32 characters (A-Z, 2-7)." >&2
  exit 2
fi
if [[ -z "$NETWORK" || -z "$SOURCE" ]]; then
  echo "ERROR: NETWORK and SOURCE must not be empty." >&2
  exit 2
fi

NETWORK_NORMALIZED=${NETWORK,,}
if [[ "$NETWORK_NORMALIZED" == "mainnet" || "$NETWORK_NORMALIZED" == "public" ]] \
  && ((MAINNET_ACKNOWLEDGED == 0)); then
  echo "ERROR: refusing NETWORK=$NETWORK without --i-understand-mainnet." >&2
  exit 2
fi

STELLAR=${STELLAR:-stellar}
if ! command -v "$STELLAR" >/dev/null 2>&1; then
  echo "ERROR: Stellar CLI '$STELLAR' not found on PATH." >&2
  exit 1
fi

TEST_USER="pause-test-user"
TEST_ADDR="GB3D44A6UX73M7S7N2GCRMYWOBKCQMJKWYZS224CPAWTXU25NUXFLKHO"
UNPAUSE_REQUIRED=0
PAUSE_ERR_FILE=""

invoke() {
  "$STELLAR" contract invoke \
    --id "$CONTRACT_ID" \
    --source-account "$SOURCE" \
    --network "$NETWORK" \
    "$@"
}

cleanup() {
  local status=$?
  trap - EXIT

  if ((UNPAUSE_REQUIRED)); then
    echo "=== Cleanup: attempting unpause ===" >&2
    if invoke --send=yes -- unpause --reason-code 4; then
      UNPAUSE_REQUIRED=0
      echo "SUCCESS: cleanup unpause completed." >&2
    else
      echo "ERROR: cleanup could not unpause the contract; check is_paused and unpause manually." >&2
      if ((status == 0)); then
        status=1
      fi
    fi
  fi

  if [[ -n "$PAUSE_ERR_FILE" ]]; then
    rm -f -- "$PAUSE_ERR_FILE"
  fi
  exit "$status"
}
trap cleanup EXIT

echo "=== STEP 1: Pausing contract ==="
# Arm cleanup before submission because a CLI/network failure can leave the
# transaction outcome uncertain.
UNPAUSE_REQUIRED=1
invoke --send=yes -- pause --reason-code 1

echo "=== STEP 2: Checking is_paused ==="
IS_PAUSED=$(invoke -- is_paused)
echo "is_paused returned: $IS_PAUSED"
if [[ "$IS_PAUSED" != "true" ]]; then
  echo "ERROR: Contract should be paused!" >&2
  exit 1
fi

echo "=== STEP 3: Attempting to register while paused (should fail) ==="
PAUSE_ERR_FILE=$(mktemp)
if invoke --send=yes -- register \
  --github-username "$TEST_USER" \
  --stellar-address "$TEST_ADDR" >"$PAUSE_ERR_FILE" 2>&1; then
  echo "ERROR: Registration succeeded but should have failed while paused!" >&2
  exit 1
fi
if ! grep -Eiq 'Paused|Contract, #[[:space:]]*7' "$PAUSE_ERR_FILE"; then
  echo "ERROR: registration failed for a reason other than the expected Paused contract error; check CLI auth/network and contract state." >&2
  exit 1
fi
echo "SUCCESS: Registration failed with the expected Paused contract error."

echo "=== STEP 4: Unpausing contract ==="
invoke --send=yes -- unpause --reason-code 4
UNPAUSE_REQUIRED=0

echo "=== STEP 5: Registering after unpause (should succeed) ==="
invoke --send=yes -- register \
  --github-username "$TEST_USER" \
  --stellar-address "$TEST_ADDR"

echo "=== STEP 6: Verifying registration ==="
REG_RECORD=$(invoke -- get_address --github-username "$TEST_USER")
echo "get_address returned: $REG_RECORD"
echo "=== SIMULATION COMPLETED SUCCESSFULLY ==="
