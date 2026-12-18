#!/usr/bin/env bash
# Offline regression tests for simulate_pause.sh.

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

BIN_DIR="$TMP_DIR/bin"
mkdir -p "$BIN_DIR"
MOCK_LOG="$TMP_DIR/stellar.log"
MOCK_STATE="$TMP_DIR/paused"
MOCK_STELLAR="$BIN_DIR/stellar"
VALID_CONTRACT_ID="CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"

cat > "$MOCK_STELLAR" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail

method=""
network=""
while (($#)); do
  if [[ "$1" == "--network" && $# -gt 1 ]]; then
    shift
    network="$1"
  fi
  if [[ "$1" == "--" ]]; then
    shift
    method="${1:-}"
    break
  fi
  shift
done
printf '%s %s\n' "$method" "$network" >> "$MOCK_LOG"

case "$method" in
  pause)
    printf 'true\n' > "$MOCK_STATE"
    ;;
  is_paused)
    if [[ "${MOCK_BAD_PAUSE_READ:-0}" == "1" ]]; then
      printf 'false\n'
    elif [[ -f "$MOCK_STATE" ]]; then
      cat "$MOCK_STATE"
    else
      printf 'false\n'
    fi
    ;;
  register)
    if [[ "${MOCK_REGISTER_ERROR:-}" == "other" ]]; then
      echo "Error(Contract, #8)" >&2
      exit 1
    fi
    if [[ -f "$MOCK_STATE" ]] && grep -qx true "$MOCK_STATE"; then
      echo "Error(Contract, #7)" >&2
      exit 1
    fi
    ;;
  unpause)
    printf 'false\n' > "$MOCK_STATE"
    ;;
  get_address)
    printf 'null\n'
    ;;
  *)
    echo "Unexpected mock method: $method" >&2
    exit 2
    ;;
esac
EOF
chmod +x "$MOCK_STELLAR"

export PATH="$BIN_DIR:$PATH"
export MOCK_LOG MOCK_STATE
export STELLAR=stellar

expect_failure() {
  local expected="$1"
  shift
  local output status=0
  output="$(bash "$ROOT/scripts/simulate_pause.sh" "$@" 2>&1)" || status=$?
  if ((status == 0)) || ! grep -qF "$expected" <<<"$output"; then
    echo "FAIL: expected failure containing '$expected'; got status $status: $output" >&2
    exit 1
  fi
}

# Invalid ID and unsafe network requests fail before invoking the CLI.
expect_failure "invalid CONTRACT_ID" "not-a-contract"
expect_failure "invalid CONTRACT_ID" ""
expect_failure "refusing NETWORK=mainnet" "$VALID_CONTRACT_ID" mainnet
expect_failure "refusing NETWORK=public" "$VALID_CONTRACT_ID" public
expect_failure "too many positional arguments" "$VALID_CONTRACT_ID" testnet admin extra
if [[ -s "$MOCK_LOG" ]]; then
  echo "FAIL: validation failures must not invoke Stellar CLI" >&2
  exit 1
fi

# Happy path, including an explicitly acknowledged mainnet alias.
: > "$MOCK_LOG"
rm -f "$MOCK_STATE"
output="$(bash "$ROOT/scripts/simulate_pause.sh" "$VALID_CONTRACT_ID" mainnet admin --i-understand-mainnet)"
if ! grep -q "SIMULATION COMPLETED SUCCESSFULLY" <<<"$output"; then
  echo "FAIL: happy path did not complete successfully: $output" >&2
  exit 1
fi
if ! grep -qx "pause mainnet" "$MOCK_LOG" \
  || ! grep -qx "unpause mainnet" "$MOCK_LOG" \
  || [[ "$(tail -n1 "$MOCK_LOG" | cut -d' ' -f1)" != "get_address" ]]; then
  echo "FAIL: happy path did not unpause before final verification" >&2
  exit 1
fi
if [[ "$(cat "$MOCK_STATE")" != "false" ]]; then
  echo "FAIL: happy path left the contract paused" >&2
  exit 1
fi

# A failure after pause must invoke cleanup unpause.
: > "$MOCK_LOG"
rm -f "$MOCK_STATE"
MOCK_BAD_PAUSE_READ=1
export MOCK_BAD_PAUSE_READ
expect_failure "Contract should be paused" "$VALID_CONTRACT_ID" testnet admin
unset MOCK_BAD_PAUSE_READ
if [[ "$(tail -n1 "$MOCK_LOG" | cut -d' ' -f1)" != "unpause" || "$(cat "$MOCK_STATE")" != "false" ]]; then
  echo "FAIL: failure cleanup did not attempt unpause" >&2
  exit 1
fi

# A non-pause registration error must not be mistaken for successful rehearsal.
: > "$MOCK_LOG"
rm -f "$MOCK_STATE"
MOCK_REGISTER_ERROR=other
export MOCK_REGISTER_ERROR
expect_failure "registration failed for a reason other than" "$VALID_CONTRACT_ID" testnet admin
unset MOCK_REGISTER_ERROR
if [[ "$(tail -n1 "$MOCK_LOG" | cut -d' ' -f1)" != "unpause" ]]; then
  echo "FAIL: unexpected registration failure did not trigger unpause" >&2
  exit 1
fi

echo "PASS: simulate_pause.sh validation, mainnet guard, happy path, and cleanup"
