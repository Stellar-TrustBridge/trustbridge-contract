#!/usr/bin/env bash
# Offline regression tests for scripts/export_registry.sh (Issue #1088).
#
# Uses a stub `stellar` binary on PATH that serves fixed
# get_registered_paginated pages from a temp directory, so no network, signer,
# or real contract is required. Covers:
#   - a multi-page export (cursor hand-off, record order, per-page roots)
#   - an empty registry
#   - an RPC error mid-export (non-zero exit, no partial or temp file left)
#   - output identical to scripts/export_registry.py for the same pages
#   - jq missing (clear error, exit 1, no RPC call, no file written)
#   - Stellar CLI missing (clear error, exit 1, no file written)
#
# Run with: make test-export-registry-sh

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

for tool in python3 jq; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    echo "FAIL: $tool is required to run these tests." >&2
    exit 1
  fi
done

BIN_DIR="$TMP_DIR/bin"
PAGES_DIR="$TMP_DIR/pages"
OUT_DIR="$TMP_DIR/out"
mkdir -p "$BIN_DIR" "$PAGES_DIR" "$OUT_DIR"
MOCK_LOG="$TMP_DIR/stellar.log"
: > "$MOCK_LOG"
CONTRACT="CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"

# Synthetic, non-sensitive addresses so no real account appears in fixtures.
ADDR_A="GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF"
ADDR_B="GBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB"
ADDR_C="GCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC"

# Stub Stellar CLI: answers get_registered_paginated with
# $MOCK_PAGES_DIR/page-<cursor>.json, and fails like a dropped RPC connection
# when the requested cursor equals $MOCK_FAIL_CURSOR.
cat > "$BIN_DIR/stellar" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
method=""
cursor=""
after_sep=0
while (($#)); do
  if [[ "$after_sep" == 1 && -z "$method" ]]; then
    method="$1"
  elif [[ "$1" == "--" ]]; then
    after_sep=1
  elif [[ "$1" == "--cursor" && $# -gt 1 ]]; then
    shift
    cursor="$1"
  fi
  shift
done
printf '%s %s\n' "$method" "$cursor" >> "$MOCK_LOG"
if [[ "$method" != "get_registered_paginated" ]]; then
  echo "Unexpected mock method: $method" >&2
  exit 2
fi
if [[ -n "${MOCK_FAIL_CURSOR:-}" && "$cursor" == "$MOCK_FAIL_CURSOR" ]]; then
  echo "error: RPC connection reset by peer" >&2
  exit 1
fi
page="$MOCK_PAGES_DIR/page-${cursor}.json"
if [[ ! -f "$page" ]]; then
  echo "error: no mock page for cursor ${cursor}" >&2
  exit 1
fi
cat "$page"
EOF
chmod +x "$BIN_DIR/stellar"

export PATH="$BIN_DIR:$PATH"
export MOCK_LOG MOCK_PAGES_DIR="$PAGES_DIR"
export STELLAR=stellar

# Fixtures --------------------------------------------------------------------

record() {
  # record <username> <address> <verified> <registered_at>
  printf '["%s",{"stellar_address":"%s","registered_at":%s,"verified":%s}]' "$1" "$2" "$4" "$3"
}

write_multi_page_fixture() {
  rm -f "$PAGES_DIR"/page-*.json
  printf '{"records":[%s,%s],"next_cursor":2,"total":3,"has_more":true,"merkle_root":"root-0"}\n' \
    "$(record octocat "$ADDR_A" true 1732800000)" \
    "$(record hubot "$ADDR_B" false 1732800001)" > "$PAGES_DIR/page-0.json"
  printf '{"records":[%s],"next_cursor":null,"total":3,"has_more":false,"merkle_root":"root-2"}\n' \
    "$(record monalisa "$ADDR_C" true 1732800002)" > "$PAGES_DIR/page-2.json"
}

write_empty_fixture() {
  rm -f "$PAGES_DIR"/page-*.json
  printf '{"records":[],"next_cursor":null,"total":0,"has_more":false,"merkle_root":"empty-root"}\n' \
    > "$PAGES_DIR/page-0.json"
}

# Helpers ---------------------------------------------------------------------

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

# run_export <output-file> — runs export_registry.sh, captures combined output
# in $OUTPUT and exit status in $STATUS.
run_export() {
  STATUS=0
  OUTPUT="$(CONTRACT_ID="$CONTRACT" SOURCE=admin NETWORK=testnet PAGE_LIMIT=2 \
    OUTPUT_FILE="$1" bash "$ROOT/scripts/export_registry.sh" 2>&1)" || STATUS=$?
}

assert_no_leftovers() {
  local leftovers
  leftovers="$(ls -A "$OUT_DIR")"
  [[ -z "$leftovers" ]] || fail "$1: expected no files in output dir, found: $leftovers"
}

# ---------- multi-page export ----------
write_multi_page_fixture
: > "$MOCK_LOG"
MULTI_OUT="$OUT_DIR/multi.json"
run_export "$MULTI_OUT"
[[ "$STATUS" == 0 ]] || fail "multi-page export: expected exit 0, got $STATUS: $OUTPUT"
grep -qF "Wrote 3 record(s) to $MULTI_OUT" <<<"$OUTPUT" || fail "multi-page export: missing summary line: $OUTPUT"
[[ "$(cat "$MOCK_LOG")" == $'get_registered_paginated 0\nget_registered_paginated 2' ]] \
  || fail "multi-page export: expected cursors 0 then 2, got: $(cat "$MOCK_LOG")"
jq -e --arg a "$ADDR_A" --arg c "$ADDR_C" '
  .schema_version == 1
  and .network == "testnet"
  and .count == 3
  and ([.records[].github_username] == ["octocat","hubot","monalisa"])
  and .records[0].stellar_address == $a
  and .records[1].verified == false
  and .records[2] == {github_username:"monalisa", stellar_address:$c, verified:true, registered_at:1732800002}
  and ([.pages[].cursor] == [0,2])
  and ([.pages[].merkle_root] == ["root-0","root-2"])
' "$MULTI_OUT" >/dev/null || fail "multi-page export: unexpected document: $(cat "$MULTI_OUT")"
echo "ok - multi-page export"

# ---------- output identical to export_registry.py ----------
PY_OUT="$OUT_DIR/python.json"
: > "$MOCK_LOG"
CONTRACT_ID="$CONTRACT" SOURCE=admin NETWORK=testnet PAGE_LIMIT=2 OUTPUT_FILE="$PY_OUT" \
  PYTHONDONTWRITEBYTECODE=1 python3 "$ROOT/scripts/export_registry.py" >/dev/null 2>&1 \
  || fail "parity: export_registry.py failed on the same fixture"
# exported_at is a wall-clock timestamp; everything else must match byte for
# byte, including key order and formatting.
python3 - "$MULTI_OUT" "$PY_OUT" <<'PY' || fail "parity: export_registry.sh and export_registry.py outputs differ"
import json, re, sys
sh, py = (open(p, encoding="utf-8").read() for p in sys.argv[1:3])
stamp = re.compile(r'"exported_at": "[0-9T:\-]+Z"')
assert len(stamp.findall(sh)) == 1 and len(stamp.findall(py)) == 1, "exported_at missing"
norm_sh, norm_py = (stamp.sub('"exported_at": "<ts>"', s) for s in (sh, py))
if norm_sh != norm_py:
    print("--- export_registry.sh\n" + norm_sh + "\n--- export_registry.py\n" + norm_py, file=sys.stderr)
    sys.exit(1)
json.loads(sh)
PY
rm -f "$MULTI_OUT" "$PY_OUT"
echo "ok - output identical to export_registry.py"

# ---------- empty registry ----------
write_empty_fixture
: > "$MOCK_LOG"
EMPTY_OUT="$OUT_DIR/empty.json"
run_export "$EMPTY_OUT"
[[ "$STATUS" == 0 ]] || fail "empty registry: expected exit 0, got $STATUS: $OUTPUT"
grep -qF "Wrote 0 record(s) to $EMPTY_OUT" <<<"$OUTPUT" || fail "empty registry: missing summary line: $OUTPUT"
[[ "$(wc -l < "$MOCK_LOG" | tr -d ' ')" == 1 ]] || fail "empty registry: expected exactly one page request"
jq -e '.count == 0 and .records == [] and (.pages | length) == 1 and .pages[0].records == []' \
  "$EMPTY_OUT" >/dev/null || fail "empty registry: unexpected document: $(cat "$EMPTY_OUT")"
rm -f "$EMPTY_OUT"
echo "ok - empty registry"

# ---------- RPC error mid-export ----------
write_multi_page_fixture
: > "$MOCK_LOG"
FAIL_OUT="$OUT_DIR/failed.json"
MOCK_FAIL_CURSOR=2 run_export "$FAIL_OUT"
[[ "$STATUS" != 0 ]] || fail "mid-export RPC error: expected non-zero exit, got 0: $OUTPUT"
grep -qF "ERROR: stellar CLI exited with 1" <<<"$OUTPUT" || fail "mid-export RPC error: missing ERROR line: $OUTPUT"
grep -qF "HINT: RPC connection dropped mid-call" <<<"$OUTPUT" || fail "mid-export RPC error: missing actionable hint: $OUTPUT"
[[ "$(cat "$MOCK_LOG")" == $'get_registered_paginated 0\nget_registered_paginated 2' ]] \
  || fail "mid-export RPC error: expected failure on the second page, got: $(cat "$MOCK_LOG")"
[[ ! -e "$FAIL_OUT" ]] || fail "mid-export RPC error: partial export file was written"
assert_no_leftovers "mid-export RPC error"
echo "ok - RPC error mid-export leaves no partial file"

# ---------- jq missing ----------
# Build a PATH holding only what the wrapper needs, so a system jq (often in
# /usr/bin) cannot leak in.
NOJQ_BIN="$TMP_DIR/nojq-bin"
mkdir -p "$NOJQ_BIN"
for tool in bash dirname python3; do
  ln -s "$(command -v "$tool")" "$NOJQ_BIN/$tool"
done
ln -s "$BIN_DIR/stellar" "$NOJQ_BIN/stellar"
BASH_BIN="$(command -v bash)"
: > "$MOCK_LOG"
NOJQ_OUT="$OUT_DIR/nojq.json"
STATUS=0
OUTPUT="$(env PATH="$NOJQ_BIN" CONTRACT_ID="$CONTRACT" SOURCE=admin NETWORK=testnet \
  OUTPUT_FILE="$NOJQ_OUT" "$BASH_BIN" "$ROOT/scripts/export_registry.sh" 2>&1)" || STATUS=$?
[[ "$STATUS" == 1 ]] || fail "jq missing: expected exit 1, got $STATUS: $OUTPUT"
grep -qF "ERROR: jq is required" <<<"$OUTPUT" || fail "jq missing: expected clear jq error, got: $OUTPUT"
[[ ! -s "$MOCK_LOG" ]] || fail "jq missing: Stellar CLI must not be invoked before preflight passes"
assert_no_leftovers "jq missing"
echo "ok - jq missing produces a clear error"

# ---------- Stellar CLI missing ----------
: > "$MOCK_LOG"
NOCLI_OUT="$OUT_DIR/nocli.json"
STATUS=0
OUTPUT="$(STELLAR=stellar-not-installed CONTRACT_ID="$CONTRACT" SOURCE=admin NETWORK=testnet \
  OUTPUT_FILE="$NOCLI_OUT" bash "$ROOT/scripts/export_registry.sh" 2>&1)" || STATUS=$?
[[ "$STATUS" == 1 ]] || fail "Stellar CLI missing: expected exit 1, got $STATUS: $OUTPUT"
grep -qF "ERROR: Stellar CLI ('stellar-not-installed') not found on PATH." <<<"$OUTPUT" \
  || fail "Stellar CLI missing: expected clear error, got: $OUTPUT"
assert_no_leftovers "Stellar CLI missing"
echo "ok - Stellar CLI missing produces a clear error"

echo "PASS: export_registry.sh offline tests"
