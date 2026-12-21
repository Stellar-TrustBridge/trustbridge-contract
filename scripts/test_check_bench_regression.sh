#!/usr/bin/env bash
# Unit tests for the threshold logic of scripts/check_bench_regression.sh
# (Issue #1049).
#
# Exercises the regression gate against small fixture baselines and fixture
# bench output: within budget, exactly at threshold, over threshold, benchmark
# missing from baseline, malformed CSV rows, and stable failure messages.
#
# Usage: bash scripts/test_check_bench_regression.sh

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

FAILED=0
fail() { printf 'test_check_bench_regression: FAIL: %s\n' "$1" >&2; FAILED=1; }

# ── fixture baseline ─────────────────────────────────────────────────────────
SAMPLES="$TMP/samples.csv"
cat > "$SAMPLES" <<'EOF'
# fixture baselines for check_bench_regression.sh tests
operation,input_label,cpu_instructions,memory_bytes
register,baseline,1000000,100000
verify,success,1000000,100000
usernames_match,10,1000000,100000
EOF

# run_case <name> <expected_exit> <stdin-file> [extra args...]
# Captures combined output in $TMP/<name>.out and returns the exit code.
run_case() {
    local name="$1" expected="$2" input="$3"
    shift 3
    local out="$TMP/$name.out"
    local rc=0
    bash scripts/check_bench_regression.sh --samples "$SAMPLES" "$@" \
        < "$input" > "$out" 2>&1 || rc=$?
    if [[ "$rc" -ne "$expected" ]]; then
        fail "$name: expected exit $expected, got $rc"
        sed 's/^/  /' "$out" >&2
    fi
    echo "$out"
}

# ── 1. within budget ─────────────────────────────────────────────────────────
IN_WITHIN="$TMP/within.csv"
cat > "$IN_WITHIN" <<'EOF'
operation,input_label,cpu_instructions,memory_bytes
register,baseline,1100000,110000
verify,success,1050000,105000
usernames_match,10,1000000,100000
EOF
OUT="$(run_case within 0 "$IN_WITHIN")"
grep -q 'PASS: all 3 benchmark sample(s) are within the 15% regression threshold.' "$OUT" \
    || fail "within: missing PASS summary line"

# ── 2. exactly at threshold (15% increase) must pass ─────────────────────────
IN_AT="$TMP/at_threshold.csv"
cat > "$IN_AT" <<'EOF'
operation,input_label,cpu_instructions,memory_bytes
register,baseline,1150000,115000
verify,success,1000000,100000
usernames_match,10,1000000,100000
EOF
OUT="$(run_case at_threshold 0 "$IN_AT")"
grep -q 'PASS: all 3 benchmark sample(s) are within the 15% regression threshold.' "$OUT" \
    || fail "at_threshold: exactly +15% must pass"
grep -q 'cpu:OK' "$OUT" || fail "at_threshold: expected cpu:OK status"

# ── 3. over threshold (16% increase) must fail ───────────────────────────────
IN_OVER="$TMP/over_threshold.csv"
cat > "$IN_OVER" <<'EOF'
operation,input_label,cpu_instructions,memory_bytes
register,baseline,1160000,100000
verify,success,1000000,100000
usernames_match,10,1000000,100000
EOF
OUT="$(run_case over_threshold 1 "$IN_OVER")"
grep -q 'cpu:REGRESS' "$OUT" || fail "over_threshold: expected cpu:REGRESS status"
grep -q 'FAIL: 1 benchmark regression(s) or cap breach(es) detected.' "$OUT" \
    || fail "over_threshold: missing stable FAIL summary line"
grep -q 'See docs/BENCHMARK_BUDGETS.md for full guidance.' "$OUT" \
    || fail "over_threshold: missing guidance line"

# ── 4. benchmark missing from baseline warns but passes ──────────────────────
IN_MISSING="$TMP/missing.csv"
cat > "$IN_MISSING" <<'EOF'
operation,input_label,cpu_instructions,memory_bytes
register,baseline,1000000,100000
verify,success,1000000,100000
usernames_match,10,1000000,100000
brand_new_op,label,500000,50000
EOF
OUT="$(run_case missing_baseline 0 "$IN_MISSING")"
grep -q 'brand_new_op:label  (no baseline — skipping regression check)' "$OUT" \
    || fail "missing_baseline: expected skip notice for unknown benchmark"
grep -q 'WARNING: 1 operation(s) had no baseline entry' "$OUT" \
    || fail "missing_baseline: expected WARNING summary line"

# ── 5. malformed CSV rows are ignored, valid rows still parsed ───────────────
IN_MALFORMED="$TMP/malformed.csv"
cat > "$IN_MALFORMED" <<'EOF'
operation,input_label,cpu_instructions,memory_bytes
register,baseline,not_a_number,100000
verify,success,1000000,also_bad
usernames_match,10,1000000,100000
EOF
OUT="$(run_case malformed 0 "$IN_MALFORMED")"
grep -q 'Parsed 1 measured entries from bench output.' "$OUT" \
    || fail "malformed: expected only the valid row to be parsed"
grep -q 'PASS: all 1 benchmark sample(s) are within the 15% regression threshold.' "$OUT" \
    || fail "malformed: expected PASS for the single valid row"

# ── 6. no parseable rows is a setup error (exit 2) ───────────────────────────
IN_EMPTY="$TMP/empty.csv"
cat > "$IN_EMPTY" <<'EOF'
operation,input_label,cpu_instructions,memory_bytes
register,baseline,not_a_number,100000
EOF
OUT="$(run_case no_rows 2 "$IN_EMPTY")"
grep -q 'ERROR: no benchmark CSV lines found in stdin.' "$OUT" \
    || fail "no_rows: expected stable no-rows error message"

# ── 7. hard absolute cap breach fails even within % threshold ───────────────
IN_CAP="$TMP/cap.csv"
cat > "$IN_CAP" <<'EOF'
operation,input_label,cpu_instructions,memory_bytes
register,baseline,1000000,100000
verify,success,1000000,100000
usernames_match,10,1000000,100000
EOF
OUT="$(run_case hard_cap 1 "$IN_CAP" --hard-cpu-cap 500000)"
grep -q 'cpu:OVER_CAP' "$OUT" || fail "hard_cap: expected cpu:OVER_CAP status"

if (( FAILED )); then
    echo "test_check_bench_regression: FAILED — see above." >&2
    exit 1
fi

echo "test_check_bench_regression: OK — threshold, cap, missing-baseline and malformed-row behavior verified"
