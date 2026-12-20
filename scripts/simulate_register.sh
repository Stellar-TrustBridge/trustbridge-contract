#!/usr/bin/env bash
# Simulate `register` via `stellar contract invoke --send=no` (no fees spent).
# Modes: baseline (short username), max (39-char username), compare (both).

set -euo pipefail

usage() {
  echo "Usage: $0 <baseline|max|compare> <CONTRACT_ID> <STELLAR_ADDR> [NETWORK] [SOURCE] [--i-understand-mainnet]" >&2
}

MAINNET_ACKNOWLEDGED=0
POSITIONAL=()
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

if ((${#POSITIONAL[@]} < 3)); then
  echo "ERROR: MODE, CONTRACT_ID and STELLAR_ADDR are required." >&2
  usage
  exit 2
fi
if ((${#POSITIONAL[@]} > 5)); then
  echo "ERROR: too many positional arguments." >&2
  usage
  exit 2
fi

MODE=${POSITIONAL[0]}
CONTRACT_ID=${POSITIONAL[1]}
STELLAR_ADDR=${POSITIONAL[2]}
NETWORK=${POSITIONAL[3]:-testnet}
SOURCE=${POSITIONAL[4]:-default}

case "$MODE" in
  baseline|max|compare) ;;
  *)
    echo "ERROR: invalid MODE '$MODE'; expected baseline, max, or compare." >&2
    usage
    exit 2
    ;;
esac

if [[ ! "$CONTRACT_ID" =~ ^C[A-Z2-7]{55}$ ]]; then
  echo "ERROR: invalid CONTRACT_ID; expected C followed by 55 base32 characters (A-Z, 2-7)." >&2
  exit 2
fi
if [[ ! "$STELLAR_ADDR" =~ ^G[A-Z2-7]{55}$ ]]; then
  echo "ERROR: invalid STELLAR_ADDR; expected G followed by 55 base32 characters (A-Z, 2-7)." >&2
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

BASELINE_USERNAME=${BASELINE_USERNAME:-octocat}
MAX_USERNAME=${MAX_USERNAME:-$(printf 'a%.0s' $(seq 1 39))}
RESULTS_FILE=${RESULTS_FILE:-simulate-register-results.txt}

simulate() {
  local username="$1"
  "$STELLAR" contract invoke \
    --id "$CONTRACT_ID" \
    --source-account "$SOURCE" \
    --network "$NETWORK" \
    --send=no \
    -- register \
    --github-username "$username" \
    --stellar-address "$STELLAR_ADDR"
}

case "$MODE" in
  baseline)
    simulate "$BASELINE_USERNAME"
    ;;
  max)
    simulate "$MAX_USERNAME"
    ;;
  compare)
    {
      echo "=== baseline (username=$BASELINE_USERNAME) ==="
      simulate "$BASELINE_USERNAME"
      echo "=== max (username=$MAX_USERNAME) ==="
      simulate "$MAX_USERNAME"
    } > "$RESULTS_FILE"
    echo "Wrote baseline and max-length simulation results to $RESULTS_FILE"
    ;;
esac
