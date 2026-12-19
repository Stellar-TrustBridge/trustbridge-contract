#!/usr/bin/env bash
# Automated tests for payout allowlist make target/script wiring (Issue #1008).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

fail() { echo "FAIL: $*" >&2; exit 1; }
pass() { echo "PASS: $*"; }

# Happy path: make target accepts required args and prints the wired command.
out="$(make -n payout-allowlist NETWORK=testnet CONTRACT_ID=CTEST 2>&1)"
echo "$out" | grep -q "CONTRACT_ID=CTEST" || fail "make target did not pass CONTRACT_ID"
echo "$out" | grep -q "NETWORK=testnet" || fail "make target did not pass NETWORK"
echo "$out" | grep -q "./scripts/payout_allowlist.sh" || fail "make target did not invoke payout_allowlist.sh"
pass "make payout-allowlist happy path wires script with required args"

# Failure path 1: empty/missing CONTRACT_ID is refused before execution.
if out="$(make payout-allowlist NETWORK=testnet CONTRACT_ID= 2>&1)"; then
  fail "expected non-zero exit for missing CONTRACT_ID"
fi
echo "$out" | grep -q "CONTRACT_ID is required" || fail "missing CONTRACT_ID error message not shown"
pass "missing CONTRACT_ID fails closed"

# Failure path 2: empty/missing NETWORK is refused before execution.
if out="$(make payout-allowlist NETWORK= CONTRACT_ID=CTEST 2>&1)"; then
  fail "expected non-zero exit for missing NETWORK"
fi
echo "$out" | grep -q "NETWORK is required" || fail "missing NETWORK error message not shown"
pass "missing NETWORK fails closed"

# Script-level happy path: payout_allowlist.py validates/prints help without a contract call.
python3 scripts/payout_allowlist.py --help >/tmp/payout_allowlist_help.txt
grep -q "payout allowlist" /tmp/payout_allowlist_help.txt || fail "python script help missing"
grep -q -- "--include-unverified" /tmp/payout_allowlist_help.txt || fail "expected flag missing from help"
pass "payout_allowlist.py --help exposes expected interface"

echo "All payout_allowlist checks passed."
