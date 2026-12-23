#!/usr/bin/env bash
# Consistency tests for .env.example (Issue #1090).
#
# Checks that .env.example:
#   - documents every operator-facing variable the scripts read,
#   - contains no Stellar secret key (S + 55 base32 chars),
#   - never assigns a flag-only setting (CONTINUE_ON_ERROR, CONFIRM), which the
#     bulk scripts ignore from the environment,
# and that the bulk scripts still ignore those flag-only variables, so the
# "flag-only" note in .env.example stays true.
#
# Self-tests the failure paths against temporary copies: a missing variable, a
# secret key, and an uncommented flag-only assignment must each fail.
#
# Usage: bash scripts/test_env_example.sh   (or: make test-env-example)

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

FAILED=0
fail() { printf 'test_env_example: FAIL: %s\n' "$1" >&2; FAILED=1; }

# Operator-facing variables that must appear (set or commented) in .env.example.
REQUIRED_VARS=(
  NETWORK SOURCE ADMIN CONTRACT_ID ALIAS STELLAR ADMIN_SOURCE
  RPC_URL FRIENDBOT_URL DRY_RUN CONFIRM_MAINNET INIT WASM_HASH_STRICT
  PAGE_LIMIT OUTPUT_FILE BATCH_SIZE PACE_MS TTL_KEEPER_PAGE_DELAY
  POLL_SECONDS MAX_RETRIES DATA_DIR START_LEDGER LOOKBACK ONESHOT
  REPORT_FILE EXPECTED_COUNT
)
# Set only by command-line flags; must never appear as an assignment.
FLAG_ONLY_VARS=(CONTINUE_ON_ERROR CONFIRM)

# check_env_file <file>: print one `env-example:` line per problem; exit 1 if any.
check_env_file() {
  local file="$1" bad=0 var
  for var in "${REQUIRED_VARS[@]}"; do
    if ! grep -qE "^(# )?${var}=" "$file"; then
      printf 'env-example: %s is not documented in %s\n' "$var" "$file"
      bad=1
    fi
  done
  for var in "${FLAG_ONLY_VARS[@]}"; do
    if grep -qE "^${var}=" "$file"; then
      printf 'env-example: %s is flag-only and must not be assigned in %s\n' "$var" "$file"
      bad=1
    fi
    if ! grep -qF "$var" "$file"; then
      printf 'env-example: flag-only %s is not explained in %s\n' "$var" "$file"
      bad=1
    fi
  done
  if grep -qE '(^|[^A-Za-z0-9])S[A-Z2-7]{55}([^A-Za-z0-9]|$)' "$file"; then
    printf 'env-example: %s contains what looks like a Stellar secret key\n' "$file"
    bad=1
  fi
  return "$bad"
}

# run_case <name> <file> <expected-exit> <expected-message-or-empty>
run_case() {
  local name="$1" file="$2" expected="$3" message="$4" rc=0
  local out="$TMP/$name.out"
  check_env_file "$file" > "$out" 2>&1 || rc=$?
  if [[ "$rc" -ne "$expected" ]]; then
    fail "$name: expected exit $expected, got $rc"
    sed 's/^/  /' "$out" >&2
  elif [[ -n "$message" ]] && ! grep -qF -- "$message" "$out"; then
    fail "$name: missing expected message: $message"
    sed 's/^/  /' "$out" >&2
  fi
}

# ── 1. The committed .env.example passes ────────────────────────────────────
run_case committed .env.example 0 ""

# ── 2. A documented variable removed → fails ────────────────────────────────
grep -vE '^(# )?PACE_MS=' .env.example > "$TMP/missing.env"
run_case missing_var "$TMP/missing.env" 1 "env-example: PACE_MS is not documented in"

# ── 3. A secret key added → fails ───────────────────────────────────────────
{ cat .env.example; printf 'SECRET=S%s\n' "$(printf 'A%.0s' $(seq 1 55))"; } > "$TMP/secret.env"
run_case secret_key "$TMP/secret.env" 1 "contains what looks like a Stellar secret key"

# ── 4. A flag-only setting assigned → fails ─────────────────────────────────
{ cat .env.example; printf 'CONTINUE_ON_ERROR=true\n'; } > "$TMP/flag.env"
run_case flag_only "$TMP/flag.env" 1 "env-example: CONTINUE_ON_ERROR is flag-only and must not be assigned"

# ── 5. The bulk scripts still ignore the flag-only variables ────────────────
# If a script starts reading one of these from the environment, the
# "flag-only" note in .env.example and scripts/README.md must be updated.
for script in scripts/bulk_verify.sh scripts/bulk_revoke.sh; do
  grep -qE '^CONTINUE_ON_ERROR=false$' "$script" \
    || fail "$script no longer hard-sets CONTINUE_ON_ERROR=false; update .env.example"
  if grep -qE '\$\{CONTINUE_ON_ERROR:' "$script"; then
    fail "$script reads CONTINUE_ON_ERROR from the environment; update .env.example"
  fi
done
grep -qE '^CONFIRM=false$' scripts/bulk_revoke.sh \
  || fail "scripts/bulk_revoke.sh no longer hard-sets CONFIRM=false; update .env.example"
grep -qE '^BATCH_SIZE="\$\{BATCH_SIZE:-25\}"$' scripts/bulk_verify.sh \
  || fail "scripts/bulk_verify.sh BATCH_SIZE default changed; update .env.example"
if grep -qE '\$\{BATCH_SIZE:' scripts/ttl_keeper.sh; then
  fail "scripts/ttl_keeper.sh now reads BATCH_SIZE from the environment; update .env.example"
fi

if (( FAILED )); then
  printf 'test_env_example: FAILED\n' >&2
  exit 1
fi

printf 'test_env_example: OK — committed file passes; missing var, secret key, and flag-only assignment are rejected\n'
