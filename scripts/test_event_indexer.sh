#!/usr/bin/env bash
# Golden and failure-path tests for the offline event indexer.

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
INDEXER="$ROOT/scripts/event_indexer.sh"
SAMPLE="$ROOT/scripts/testdata/getEvents.sample.json"
GOLDEN="$ROOT/scripts/testdata/event_indexer.golden.jsonl"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

if ! command -v jq >/dev/null 2>&1; then
  echo "ERROR: jq is required to test the event indexer." >&2
  exit 1
fi

if [[ ! -f "$SAMPLE" ]]; then
  echo "ERROR: event sample fixture not found: $SAMPLE" >&2
  exit 1
fi

DATA_DIR="$TMP_DIR/golden-indexer"
if ! MOCK_RESPONSE="$SAMPLE" CONTRACT_ID=C_MOCK ONESHOT=1 \
  NETWORK=testnet DATA_DIR="$DATA_DIR" "$INDEXER" >"$TMP_DIR/happy.log" 2>&1; then
  echo "FAIL: event indexer failed on the sample fixture:" >&2
  sed 's/^/  /' "$TMP_DIR/happy.log" >&2
  exit 1
fi

EVENTS_FILE="$DATA_DIR/events-testnet.jsonl"
NORMALIZED="$TMP_DIR/events.normalized.jsonl"
if [[ ! -f "$EVENTS_FILE" ]]; then
  echo "FAIL: indexer did not create its JSONL output." >&2
  exit 1
fi
sed -E 's/"indexed_at":"[^"]*"/"indexed_at":"<timestamp>"/g' \
  "$EVENTS_FILE" > "$NORMALIZED"

if [[ "${UPDATE_GOLDEN:-0}" == "1" ]]; then
  cp "$NORMALIZED" "$GOLDEN"
  echo "UPDATED: $GOLDEN — review the diff and commit it with the fixture change."
elif ! diff -u "$GOLDEN" "$NORMALIZED"; then
  echo "FAIL: indexer output differs from $GOLDEN." >&2
  echo "If the change is intentional, run UPDATE_GOLDEN=1 make test-event-indexer and review the diff." >&2
  exit 1
fi

# Failure 1: a live run without a contract id must fail before attempting RPC.
if output="$(
  CONTRACT_ID= MOCK_RESPONSE= DATA_DIR="$TMP_DIR/no-contract" "$INDEXER" 2>&1
)"; then
  echo "FAIL: indexer accepted a missing CONTRACT_ID without MOCK_RESPONSE." >&2
  exit 1
fi
if ! grep -qF "ERROR: set CONTRACT_ID=<C...>" <<<"$output"; then
  echo "FAIL: missing CONTRACT_ID did not return its documented error: $output" >&2
  exit 1
fi

# Failure 2: malformed JSON is rejected before any events or cursor are written.
printf '{not valid json\n' > "$TMP_DIR/malformed.json"
if output="$(
  MOCK_RESPONSE="$TMP_DIR/malformed.json" CONTRACT_ID=C_MOCK ONESHOT=1 \
    MAX_RETRIES=5 POLL_SECONDS=0 DATA_DIR="$TMP_DIR/malformed-indexer" \
    "$INDEXER" 2>&1
)"; then
  echo "FAIL: indexer accepted malformed JSON." >&2
  exit 1
fi
if ! grep -qF "invalid getEvents response: expected JSON-RPC 2.0 with result.events array and non-empty event ids" <<<"$output"; then
  echo "FAIL: malformed JSON did not return its documented error: $output" >&2
  exit 1
fi
if [[ "$(grep -cF "invalid getEvents response:" <<<"$output")" -ne 1 ]]; then
  echo "FAIL: mock response was retried after a malformed fixture." >&2
  exit 1
fi
if [[ -s "$TMP_DIR/malformed-indexer/events-testnet.jsonl" \
  || -f "$TMP_DIR/malformed-indexer/cursor-testnet.json" ]]; then
  echo "FAIL: malformed response left partial event or cursor state." >&2
  exit 1
fi

# Failure 3: a well-formed JSON-RPC error is surfaced and exits non-zero.
printf '%s\n' \
  '{"jsonrpc":"2.0","id":1,"error":{"code":-32000,"message":"fixture RPC failure"}}' \
  > "$TMP_DIR/rpc-error.json"
if output="$(
  MOCK_RESPONSE="$TMP_DIR/rpc-error.json" CONTRACT_ID=C_MOCK ONESHOT=1 \
    MAX_RETRIES=5 POLL_SECONDS=0 DATA_DIR="$TMP_DIR/rpc-error-indexer" \
    "$INDEXER" 2>&1
)"; then
  echo "FAIL: indexer accepted a JSON-RPC error response." >&2
  exit 1
fi
if ! grep -qF "RPC error: fixture RPC failure" <<<"$output"; then
  echo "FAIL: JSON-RPC failure was not surfaced: $output" >&2
  exit 1
fi
if [[ "$(grep -cF "RPC error: fixture RPC failure" <<<"$output")" -ne 1 ]] \
  || ! grep -qF "mock response processing failed — exiting" <<<"$output"; then
  echo "FAIL: mock RPC error was retried instead of failing once." >&2
  exit 1
fi

echo "PASS: event_indexer.sh golden output and 3 failure paths"
