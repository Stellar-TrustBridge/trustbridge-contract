#!/usr/bin/env bash
# Offline regression tests for bulk_verify.sh (Issue #1045).
#
# Uses a stub `stellar` binary on PATH so no network, signer, or real contract
# is required. Covers the happy path, duplicate usernames, unregistered
# usernames, CLI failure handling and exit codes, batching/limit flags, the
# per-username fallback when the contract has no batch_verify, and the mainnet
# guard (--yes, non-interactive refusal, interactive prompt, confirmation
# audit line).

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
    printf '{"successful": %s, "failed": %s}\n' "$ok" "$((count - ok))"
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

run_bulk_mainnet() {
  bash "$ROOT/scripts/bulk_verify.sh" \
    --contract "$VALID_CONTRACT_ID" \
    --source admin-identity \
    --network mainnet \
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

# ---------- mainnet guard: non-interactive run without --yes is refused ----------
: > "$MOCK_LOG"
status=0
output="$(run_bulk_mainnet --file "$TMP_DIR/one.txt" </dev/null 2>&1)" || status=$?
if ((status == 0)) || ! grep -qF "refusing non-interactive mainnet run without --yes" <<<"$output"; then
  echo "FAIL: non-interactive mainnet run without --yes must be refused; got status $status: $output" >&2
  exit 1
fi
if [[ -s "$MOCK_LOG" ]]; then
  echo "FAIL: refused mainnet run must not invoke the Stellar CLI" >&2
  exit 1
fi

# ---------- mainnet guard: a piped answer is not a TTY, so it is refused too ----------
: > "$MOCK_LOG"
status=0
output="$(echo yes | run_bulk_mainnet --file "$TMP_DIR/one.txt" 2>&1)" || status=$?
if ((status == 0)) || ! grep -qF "refusing non-interactive mainnet run without --yes" <<<"$output"; then
  echo "FAIL: a piped mainnet answer must not count as interactive confirmation: $output" >&2
  exit 1
fi
if [[ -s "$MOCK_LOG" ]]; then
  echo "FAIL: piped mainnet refusal must not invoke the Stellar CLI" >&2
  exit 1
fi

# ---------- mainnet guard: --yes runs and records the confirmation in the audit log ----------
: > "$MOCK_LOG"
MAINNET_AUDIT="$TMP_DIR/mainnet-audit.log"
output="$(run_bulk_mainnet --file "$TMP_DIR/happy.txt" --yes --audit-log "$MAINNET_AUDIT")"
if ! grep -q "Verified:  3" <<<"$output" || ! grep -q "Failed:    0" <<<"$output"; then
  echo "FAIL: --yes mainnet run summary wrong: $output" >&2
  exit 1
fi
if [[ "$(grep -c '"result":"confirmed"' "$MAINNET_AUDIT" || true)" != "1" ]]; then
  echo "FAIL: --yes mainnet run must record exactly one confirmation line: $(cat "$MAINNET_AUDIT")" >&2
  exit 1
fi
if ! grep -qF '"scope":"run","target":"mainnet","network":"mainnet","result":"confirmed","detail":"confirmed via --yes"' "$MAINNET_AUDIT"; then
  echo "FAIL: mainnet confirmation audit line malformed: $(cat "$MAINNET_AUDIT")" >&2
  exit 1
fi
if [[ "$(head -1 "$MAINNET_AUDIT")" != *'"scope":"run"'* ]]; then
  echo "FAIL: confirmation audit line must come before any batch line: $(head -1 "$MAINNET_AUDIT")" >&2
  exit 1
fi

# ---------- testnet runs record no confirmation line ----------
: > "$MOCK_LOG"
TESTNET_AUDIT="$TMP_DIR/testnet-audit.log"
output="$(run_bulk --file "$TMP_DIR/happy.txt" --audit-log "$TESTNET_AUDIT")"
if grep -q '"result":"confirmed"' "$TESTNET_AUDIT"; then
  echo "FAIL: testnet runs must not record a mainnet confirmation" >&2
  exit 1
fi

# ---------- mainnet --dry-run needs no confirmation and submits nothing ----------
: > "$MOCK_LOG"
DRY_MAINNET_AUDIT="$TMP_DIR/mainnet-dry-audit.log"
output="$(run_bulk_mainnet --file "$TMP_DIR/happy.txt" --dry-run --audit-log "$DRY_MAINNET_AUDIT")"
if ! grep -q "Dry-run:   3" <<<"$output"; then
  echo "FAIL: mainnet dry-run should report skipped usernames: $output" >&2
  exit 1
fi
if [[ -s "$MOCK_LOG" ]]; then
  echo "FAIL: mainnet dry-run must not invoke the Stellar CLI" >&2
  exit 1
fi
if grep -q '"result":"confirmed"' "$DRY_MAINNET_AUDIT"; then
  echo "FAIL: mainnet dry-run must not record a confirmation" >&2
  exit 1
fi

# ---------- mainnet guard: interactive prompt paths ----------
# These need a real TTY, so they run only where python3 has the pty module
# (Linux/macOS); on Windows they are skipped.
if command -v python3 >/dev/null 2>&1 && python3 -c 'import pty' >/dev/null 2>&1; then
  pty_mainnet() {
    # $1 = answer typed at the prompt, $2 = list file, remaining args = extra flags
    local answer="$1" listfile="$2"
    shift 2
    python3 - "$answer" "$ROOT/scripts/bulk_verify.sh" "$VALID_CONTRACT_ID" "$listfile" "$TMP_DIR" "$@" <<'PY'
import os, pty, select, sys
answer, script, contract, listfile, tmpdir = sys.argv[1:6]
audit = os.path.join(tmpdir, "pty-audit.log")
argv = ["bash", script, "--contract", contract, "--source", "admin-identity",
        "--network", "mainnet", "--pace-ms", "0", "--file", listfile,
        "--audit-log", audit] + sys.argv[6:]
pid, fd = pty.fork()
if pid == 0:
    os.execvp("bash", argv)
out = b""
answered = False
while True:
    try:
        ready, _, _ = select.select([fd], [], [], 20)
    except OSError:
        break
    if not ready:
        break
    try:
        chunk = os.read(fd, 4096)
    except OSError:
        break
    if not chunk:
        break
    out += chunk
    if not answered and b"Type 'yes'" in out:
        os.write(fd, answer.encode() + b"\n")
        answered = True
_, status = os.waitpid(pid, 0)
sys.stdout.write(out.decode("utf-8", "ignore"))
sys.exit(os.waitstatus_to_exitcode(status))
PY
  }

  : > "$MOCK_LOG"
  rm -f "$TMP_DIR/pty-audit.log"
  status=0
  output="$(pty_mainnet no "$TMP_DIR/one.txt" 2>&1)" || status=$?
  if ((status == 0)) || ! grep -qF "Aborted." <<<"$output"; then
    echo "FAIL: answering 'no' at the mainnet prompt must abort; got status $status: $output" >&2
    exit 1
  fi
  if [[ -s "$MOCK_LOG" ]]; then
    echo "FAIL: aborted mainnet prompt must not invoke the Stellar CLI" >&2
    exit 1
  fi
  if [[ -f "$TMP_DIR/pty-audit.log" ]] && grep -q '"result":"confirmed"' "$TMP_DIR/pty-audit.log"; then
    echo "FAIL: aborted mainnet prompt must not record a confirmation" >&2
    exit 1
  fi

  : > "$MOCK_LOG"
  rm -f "$TMP_DIR/pty-audit.log"
  status=0
  output="$(pty_mainnet yes "$TMP_DIR/one.txt" 2>&1)" || status=$?
  if ((status != 0)) || ! grep -q "Verified:  1" <<<"$output"; then
    echo "FAIL: answering 'yes' at the mainnet prompt should verify (status $status): $output" >&2
    exit 1
  fi
  if ! grep -qF '"detail":"confirmed via interactive prompt"' "$TMP_DIR/pty-audit.log"; then
    echo "FAIL: interactive mainnet confirmation must be recorded: $(cat "$TMP_DIR/pty-audit.log" 2>/dev/null)" >&2
    exit 1
  fi
fi

echo "PASS: bulk_verify.sh validation, happy path, duplicates, unregistered, failures, batching, fallback, and mainnet guard"
