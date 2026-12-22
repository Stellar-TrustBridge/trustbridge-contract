#!/usr/bin/env bash
# Offline regression tests for bulk_verify.sh (Issue #1045).
#
# Uses a stub `stellar` binary on PATH so no network, signer, or real contract
# is required. Covers the happy path, duplicate usernames, unregistered
# usernames, CLI failure handling and exit codes, batching/limit flags, and
# the per-username fallback when the contract has no batch_verify.

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

BIN_DIR="$TMP_DIR/bin"
mkdir -p "$BIN_DIR"
MOCK_LOG="$TMP_DIR/stellar.log"
MOCK_STELLAR="$BIN_DIR/stellar"
VALID_CONTRACT_ID="CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"

cat > "$MOCK_STELLAR" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail

method=""
while (($#)); do
  if [[ "$1" == "--" ]]; then
    shift
    method="${1:-}"
    break
  fi
  shift
done

# Record the method plus the usernames argument so tests can assert batching.
usernames=""
prev=""
for arg in "$@"; do
  if [[ "$prev" == "--usernames" ]]; then
    usernames="$arg"
  fi
  prev="$arg"
done
printf '%s %s\n' "$method" "$usernames" >> "$MOCK_LOG"

case "$method" in
  batch_verify)
    if [[ "${MOCK_BATCH_MISSING:-0}" == "1" ]]; then
      echo "error: unrecognized subcommand 'batch_verify'" >&2
      exit 1
    fi
    if [[ "${MOCK_BATCH_FAIL:-0}" == "1" ]]; then
      echo "Error(Contract, #13)" >&2
      exit 1
    fi
    # Count usernames in the JSON array and subtract any unregistered ones.
    count=$(grep -o '"' <<<"$usernames" | wc -l | tr -d ' ')
    count=$(( count / 2 ))
    ok=$count
    if [[ -n "${MOCK_UNREGISTERED:-}" ]]; then
      IFS=',' read -ra entries <<<"${usernames//[\[\]\"]/}"
      ok=0
      for entry in "${entries[@]}"; do
        if [[ ",${MOCK_UNREGISTERED}," != *",${entry},"* ]]; then
          ok=$((ok + 1))
        fi
      done
    fi
    printf 'BatchSummary { successful: %s, failed: %s }\n' "$ok" "$((count - ok))"
    ;;
  verify)
    if [[ "${MOCK_VERIFY_FAIL:-0}" == "1" ]]; then
      echo "Error(Contract, #13)" >&2
      exit 1
    fi
    ;;
  *)
    echo "Unexpected mock method: $method" >&2
    exit 2
    ;;
esac
EOF
chmod +x "$MOCK_STELLAR"

export PATH="$BIN_DIR:$PATH"
export MOCK_LOG
export STELLAR=stellar

run_bulk() {
  bash "$ROOT/scripts/bulk_verify.sh" \
    --contract "$VALID_CONTRACT_ID" \
    --source admin-identity \
    --network testnet \
    --pace-ms 0 \
    "$@"
}

expect_failure() {
  local expected="$1"
  shift
  local output status=0
  output="$(run_bulk "$@" 2>&1)" || status=$?
  if ((status == 0)) || ! grep -qF -- "$expected" <<<"$output"; then
    echo "FAIL: expected failure containing '$expected'; got status $status: $output" >&2
    exit 1
  fi
}

# ---------- validation failures (must not invoke the CLI) ----------
: > "$MOCK_LOG"
expect_failure "--file is required" --network testnet
expect_failure "file not found" --file "$TMP_DIR/missing.txt"
printf 'octocat\n' > "$TMP_DIR/one.txt"
expect_failure "--batch-size must be a positive integer" --file "$TMP_DIR/one.txt" --batch-size abc
if [[ -s "$MOCK_LOG" ]]; then
  echo "FAIL: validation failures must not invoke Stellar CLI" >&2
  exit 1
fi

# ---------- happy path: batched verify ----------
: > "$MOCK_LOG"
printf 'alice\nbob\ncarol\n' > "$TMP_DIR/happy.txt"
output="$(run_bulk --file "$TMP_DIR/happy.txt")"
if ! grep -q "Verified:  3" <<<"$output" || ! grep -q "Failed:    0" <<<"$output"; then
  echo "FAIL: happy path summary wrong: $output" >&2
  exit 1
fi
if [[ "$(grep -c '^batch_verify ' "$MOCK_LOG")" != "1" ]]; then
  echo "FAIL: happy path should issue exactly one batch_verify call" >&2
  exit 1
fi

# ---------- batching: --batch-size splits into pages ----------
: > "$MOCK_LOG"
printf 'u1\nu2\nu3\nu4\nu5\n' > "$TMP_DIR/five.txt"
output="$(run_bulk --file "$TMP_DIR/five.txt" --batch-size 2)"
if [[ "$(grep -c '^batch_verify ' "$MOCK_LOG")" != "3" ]]; then
  echo "FAIL: --batch-size 2 over 5 usernames should issue 3 batch_verify calls" >&2
  exit 1
fi
if ! grep -q "Batches:   3" <<<"$output"; then
  echo "FAIL: batch count not reported: $output" >&2
  exit 1
fi

# ---------- batching: --batch-size is clamped to MAX_WRITE_BATCH (25) ----------
: > "$MOCK_LOG"
for i in $(seq 1 30); do echo "user$i"; done > "$TMP_DIR/thirty.txt"
output="$(run_bulk --file "$TMP_DIR/thirty.txt" --batch-size 100)"
if [[ "$(grep -c '^batch_verify ' "$MOCK_LOG")" != "2" ]]; then
  echo "FAIL: --batch-size 100 should clamp to 25 and issue 2 batch_verify calls" >&2
  exit 1
fi

# ---------- duplicate usernames are counted as partial success ----------
: > "$MOCK_LOG"
printf 'alice\nalice\nbob\n' > "$TMP_DIR/dupes.txt"
status=0
output="$(MOCK_UNREGISTERED=alice run_bulk --file "$TMP_DIR/dupes.txt")" || status=$?
if ((status == 0)); then
  echo "FAIL: duplicate usernames should exit non-zero (partial batch)" >&2
  exit 1
fi
if ! grep -q "PARTIAL:" <<<"$output" || ! grep -q "Failed:    2" <<<"$output"; then
  echo "FAIL: duplicate usernames not reported as partial: $output" >&2
  exit 1
fi

# ---------- unregistered usernames are counted as failed ----------
: > "$MOCK_LOG"
printf 'alice\nghost\n' > "$TMP_DIR/unreg.txt"
status=0
output="$(MOCK_UNREGISTERED=ghost run_bulk --file "$TMP_DIR/unreg.txt")" || status=$?
if ((status == 0)); then
  echo "FAIL: unregistered username should exit non-zero" >&2
  exit 1
fi
if ! grep -q "Failed:    1" <<<"$output"; then
  echo "FAIL: unregistered username not counted as failed: $output" >&2
  exit 1
fi

# ---------- CLI failure: hard batch error stops without --continue-on-error ----------
: > "$MOCK_LOG"
printf 'alice\nbob\n' > "$TMP_DIR/fail.txt"
status=0
output="$(MOCK_BATCH_FAIL=1 run_bulk --file "$TMP_DIR/fail.txt" 2>&1)" || status=$?
if ((status == 0)); then
  echo "FAIL: hard batch failure should exit non-zero" >&2
  exit 1
fi
if ! grep -q "Stopping on first error" <<<"$output"; then
  echo "FAIL: hard batch failure should stop on first error: $output" >&2
  exit 1
fi

# ---------- CLI failure: --continue-on-error keeps going ----------
: > "$MOCK_LOG"
printf 'alice\nbob\n' > "$TMP_DIR/fail2.txt"
status=0
output="$(MOCK_BATCH_FAIL=1 run_bulk --file "$TMP_DIR/fail2.txt" --continue-on-error 2>&1)" || status=$?
if ((status == 0)); then
  echo "FAIL: hard batch failure should still exit non-zero with --continue-on-error" >&2
  exit 1
fi
if grep -q "Stopping on first error" <<<"$output"; then
  echo "FAIL: --continue-on-error should not stop on first error: $output" >&2
  exit 1
fi

# ---------- fallback: contract without batch_verify uses per-username verify ----------
: > "$MOCK_LOG"
printf 'alice\nbob\n' > "$TMP_DIR/fallback.txt"
output="$(MOCK_BATCH_MISSING=1 run_bulk --file "$TMP_DIR/fallback.txt")"
if ! grep -q "fell back to per-username verify" <<<"$output"; then
  echo "FAIL: missing batch_verify should fall back to per-username verify: $output" >&2
  exit 1
fi
if [[ "$(grep -c '^verify ' "$MOCK_LOG")" != "2" ]]; then
  echo "FAIL: fallback should issue one verify call per username" >&2
  exit 1
fi

# ---------- --no-batch forces per-username verify ----------
: > "$MOCK_LOG"
output="$(run_bulk --file "$TMP_DIR/happy.txt" --no-batch)"
if [[ "$(grep -c '^verify ' "$MOCK_LOG")" != "3" ]] || [[ "$(grep -c '^batch_verify ' "$MOCK_LOG")" != "0" ]]; then
  echo "FAIL: --no-batch should issue only per-username verify calls" >&2
  exit 1
fi

# ---------- --dry-run submits no transactions ----------
: > "$MOCK_LOG"
output="$(run_bulk --file "$TMP_DIR/happy.txt" --dry-run)"
if [[ -s "$MOCK_LOG" ]]; then
  echo "FAIL: --dry-run must not invoke Stellar CLI" >&2
  exit 1
fi
if ! grep -q "Dry-run:   3" <<<"$output"; then
  echo "FAIL: --dry-run should report skipped usernames: $output" >&2
  exit 1
fi

# ---------- mainnet guard: non-interactive without --yes is refused ----------
: > "$MOCK_LOG"
status=0
output="$(printf 'yes\n' | bash "$ROOT/scripts/bulk_verify.sh" \
  --contract "$VALID_CONTRACT_ID" \
  --source admin-identity \
  --network mainnet \
  --pace-ms 0 \
  --file "$TMP_DIR/happy.txt" 2>&1)" || status=$?
if ((status == 0)) || ! grep -qF "non-interactive mainnet bulk verify requires --yes" <<<"$output"; then
  echo "FAIL: non-interactive mainnet without --yes must fail: status=$status output=$output" >&2
  exit 1
fi
if [[ -s "$MOCK_LOG" ]]; then
  echo "FAIL: refused non-interactive mainnet run must not invoke Stellar CLI" >&2
  exit 1
fi

# ---------- mainnet guard: interactive TTY 'no' aborts without calling CLI ----------
: > "$MOCK_LOG"
TTY_NO_AUDIT="$TMP_DIR/tty-no-audit.log"
status=0
output="$(python3 - "$ROOT/scripts/bulk_verify.sh" "$VALID_CONTRACT_ID" "$TMP_DIR/happy.txt" "$TTY_NO_AUDIT" <<'PY'
import os, pty, subprocess, sys
script, cid, fpath, audit = sys.argv[1:5]
master, slave = pty.openpty()
proc = subprocess.Popen(
    ["bash", script, "--contract", cid, "--source", "admin-identity", "--network", "mainnet", "--pace-ms", "0", "--file", fpath, "--audit-log", audit],
    stdin=slave, stdout=slave, stderr=slave, close_fds=True,
)
os.close(slave)
buf = b""
sent = False
while True:
    try:
        chunk = os.read(master, 1024)
        if not chunk:
            break
        buf += chunk
        if not sent and b"confirm mainnet bulk verify" in buf:
            os.write(master, b"no\n")
            sent = True
    except OSError:
        break
os.close(master)
rc = proc.wait()
sys.stdout.write(buf.decode("utf-8", "replace"))
sys.exit(rc)
PY
)" || status=$?
if ((status == 0)) || ! grep -qF "Aborted." <<<"$output"; then
  echo "FAIL: interactive mainnet 'no' must abort: status=$status output=$output" >&2
  exit 1
fi
if [[ -s "$MOCK_LOG" ]]; then
  echo "FAIL: aborted interactive mainnet run must not invoke Stellar CLI" >&2
  exit 1
fi

# ---------- mainnet guard: --yes succeeds and logs confirmation in audit log ----------
: > "$MOCK_LOG"
MAINNET_YES_AUDIT="$TMP_DIR/mainnet-yes-audit.log"
output="$(bash "$ROOT/scripts/bulk_verify.sh" \
  --contract "$VALID_CONTRACT_ID" \
  --source admin-identity \
  --network mainnet \
  --yes \
  --pace-ms 0 \
  --file "$TMP_DIR/happy.txt" \
  --audit-log "$MAINNET_YES_AUDIT")"
if ! grep -q "Verified:  3" <<<"$output" || [[ "$(grep -c '^batch_verify ' "$MOCK_LOG")" != "1" ]]; then
  echo "FAIL: mainnet --yes should verify batch: $output" >&2
  exit 1
fi
if ! grep -q '"scope":"mainnet_guard","target":"mainnet","network":"mainnet","result":"confirmed","detail":"confirmed via --yes"' "$MAINNET_YES_AUDIT"; then
  echo "FAIL: mainnet --yes confirmation missing from audit log: $(cat "$MAINNET_YES_AUDIT")" >&2
  exit 1
fi

# ---------- mainnet guard: interactive TTY 'yes' succeeds and logs confirmation ----------
: > "$MOCK_LOG"
TTY_YES_AUDIT="$TMP_DIR/tty-yes-audit.log"
output="$(python3 - "$ROOT/scripts/bulk_verify.sh" "$VALID_CONTRACT_ID" "$TMP_DIR/happy.txt" "$TTY_YES_AUDIT" <<'PY'
import os, pty, subprocess, sys
script, cid, fpath, audit = sys.argv[1:5]
master, slave = pty.openpty()
proc = subprocess.Popen(
    ["bash", script, "--contract", cid, "--source", "admin-identity", "--network", "mainnet", "--pace-ms", "0", "--file", fpath, "--audit-log", audit],
    stdin=slave, stdout=slave, stderr=slave, close_fds=True,
)
os.close(slave)
buf = b""
sent = False
while True:
    try:
        chunk = os.read(master, 1024)
        if not chunk:
            break
        buf += chunk
        if not sent and b"confirm mainnet bulk verify" in buf:
            os.write(master, b"yes\n")
            sent = True
    except OSError:
        break
os.close(master)
rc = proc.wait()
sys.stdout.write(buf.decode("utf-8", "replace"))
sys.exit(rc)
PY
)"
if ! grep -q "Verified:  3" <<<"$output" || [[ "$(grep -c '^batch_verify ' "$MOCK_LOG")" != "1" ]]; then
  echo "FAIL: interactive mainnet 'yes' should verify batch: $output" >&2
  exit 1
fi
if ! grep -q '"scope":"mainnet_guard","target":"mainnet","network":"mainnet","result":"confirmed","detail":"confirmed interactively"' "$TTY_YES_AUDIT"; then
  echo "FAIL: interactive mainnet confirmation missing from audit log: $(cat "$TTY_YES_AUDIT")" >&2
  exit 1
fi

# ---------- mainnet guard: --dry-run on mainnet requires no --yes and sends nothing ----------
: > "$MOCK_LOG"
output="$(bash "$ROOT/scripts/bulk_verify.sh" \
  --contract "$VALID_CONTRACT_ID" \
  --source admin-identity \
  --network mainnet \
  --dry-run \
  --pace-ms 0 \
  --file "$TMP_DIR/happy.txt")"
if [[ -s "$MOCK_LOG" ]] || ! grep -q "Dry-run:   3" <<<"$output"; then
  echo "FAIL: mainnet --dry-run without --yes should succeed without calling CLI: $output" >&2
  exit 1
fi

echo "PASS: bulk_verify.sh validation, happy path, duplicates, unregistered, failures, batching, fallback, and mainnet guard"
