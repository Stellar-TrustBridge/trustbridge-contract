#!/usr/bin/env bash
# Detection self-tests for scripts/check_event_topics.sh (Issues #794, #1087).
#
# Runs scripts/check_event_topics.sh against isolated temporary copies of
# src/events.rs, scripts/event_indexer.sh, and scripts/testdata/getEvents.sample.json
# and asserts exit codes and diagnostic messages for:
#
#   1. clean pair                    -> exit 0, OK summary
#   2. non-C locale (LC_ALL/COLLATE) -> exit 0, no `comm: file is not in sorted order`
#   3. event missing from table      -> exit 1, missing-topic diagnostic
#   4. stale TOPIC_TABLE row         -> exit 1, stale-row diagnostic
#   5. two structs colliding on one  -> exit 1, exact collision message format
#      derived symbol                   naming both structs and file:line (Issue #794)
#   6. duplicate TOPIC_TABLE row     -> exit 1, duplicate-row diagnostic
#   7. empty / unparseable events.rs -> exit 1, "no event structs found" error
#   8. missing TOPIC_TABLE           -> exit 1, "could not parse TOPIC_TABLE" error
#
# The real repo is never modified. Local only; not wired into CI.
#
# Usage: bash scripts/test_check_event_topics_message.sh
#        (or: make event-topics-test / make event-topics-message-test)

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

BASH_BIN="${BASH:-bash}"

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

FAILED=0
PASSED=0
fail() { printf 'test_check_event_topics_message: FAIL: %s\n' "$1" >&2; FAILED=1; }

# make_tree <name>: copy the checker and its inputs into $TMP/<name>.
make_tree() {
  local dir="$TMP/$1"
  mkdir -p "$dir/scripts/testdata" "$dir/src"
  cp "$ROOT/scripts/check_event_topics.sh" "$dir/scripts/check_event_topics.sh"
  cp "$ROOT/scripts/event_indexer.sh" "$dir/scripts/event_indexer.sh"
  cp "$ROOT/scripts/testdata/getEvents.sample.json" "$dir/scripts/testdata/getEvents.sample.json"
  cp "$ROOT/src/events.rs" "$dir/src/events.rs"
  if command -v chmod >/dev/null 2>&1; then
    chmod +x "$dir/scripts/check_event_topics.sh" "$dir/scripts/event_indexer.sh"
  fi
  echo "$dir"
}

# append_topic_row <indexer-file> <row>: insert <row> before the closing TOPICS
# marker of TOPIC_TABLE (portable across GNU and BSD awk).
append_topic_row() {
  local file="$1" row="$2"
  awk -v row="$row" '
    /^TOPIC_TABLE="\$\(cat <<.TOPICS./ { inside = 1 }
    inside && /^TOPICS$/ { print row; inside = 0; inserted = 1 }
    { print }
    END { if (!inserted) exit 1 }
  ' "$file" > "$file.new"
  mv "$file.new" "$file"
  if command -v chmod >/dev/null 2>&1; then
    chmod +x "$file"
  fi
}

# run_case <name> <dir> <expected-exit> [KEY=VAL ...]: run the checker against
# <dir>, assert the exit code, and set OUT to the captured combined output.
run_case() {
  local name="$1" dir="$2" expected="$3" rc=0
  shift 3
  OUT="$TMP/$name.out"
  if (( $# > 0 )); then
    env "$@" "$BASH_BIN" "$dir/scripts/check_event_topics.sh" > "$OUT" 2>&1 || rc=$?
  else
    "$BASH_BIN" "$dir/scripts/check_event_topics.sh" > "$OUT" 2>&1 || rc=$?
  fi
  if [[ "$rc" -ne "$expected" ]]; then
    fail "$name: expected exit $expected, got $rc"
    sed 's/^/  /' "$OUT" >&2
  else
    PASSED=$((PASSED + 1))
  fi
}

# expect <name> <out-file> <fixed-string>
expect() {
  if grep -qF -- "$3" "$2"; then
    PASSED=$((PASSED + 1))
  else
    fail "$1: missing expected output: $3"
    sed 's/^/  /' "$2" >&2
  fi
}

# reject <name> <out-file> <fixed-string>
reject() {
  if grep -qF -- "$3" "$2"; then
    fail "$1: unexpected output: $3"
    sed 's/^/  /' "$2" >&2
  else
    PASSED=$((PASSED + 1))
  fi
}

# Pick an available UTF-8 locale to exercise non-C collation (e.g. underscore vs
# letter ordering in role_grant_pending_event vs role_granted_event).
pick_utf8_locale() {
  local available cand
  if command -v locale >/dev/null 2>&1; then
    available="$(locale -a 2>/dev/null || true)"
    for cand in en_US.UTF-8 en_US.utf8 C.UTF-8 C.utf8; do
      if grep -qxF "$cand" <<<"$available"; then
        echo "$cand"
        return
      fi
    done
  fi
  echo "en_US.UTF-8"
}

FAILED_FOOTER='event-topics: FAILED — see above.'

# ── 1. Clean pair ───────────────────────────────────────────────────────────
DIR="$(make_tree clean)"
run_case clean "$DIR" 0
expect clean "$OUT" 'event-topics: OK — '
expect clean "$OUT" 'event symbols classified, replay is idempotent'
reject clean "$OUT" "$FAILED_FOOTER"
reject clean "$OUT" 'not in sorted order'

# ── 2. Locale-independent sort/comm under UTF-8 collation ───────────────────
TEST_LOCALE="$(pick_utf8_locale)"
DIR="$(make_tree locale_utf8)"
run_case locale_utf8 "$DIR" 0 "LC_ALL=$TEST_LOCALE" "LANG=$TEST_LOCALE" "LC_COLLATE=$TEST_LOCALE"
expect locale_utf8 "$OUT" 'event-topics: OK — '
reject locale_utf8 "$OUT" 'not in sorted order'
reject locale_utf8 "$OUT" 'comm:'
reject locale_utf8 "$OUT" "$FAILED_FOOTER"

# ── 3. Event missing from TOPIC_TABLE ───────────────────────────────────────
DIR="$(make_tree missing_from_table)"
cat >> "$DIR/src/events.rs" <<'EOF'

pub struct SyntheticMissingEvent {
    pub x: u32,
}
EOF
run_case missing_from_table "$DIR" 1
expect missing_from_table "$OUT" 'event-topics: these events are emitted by src/events.rs but absent from TOPIC_TABLE in scripts/event_indexer.sh:'
expect missing_from_table "$OUT" '  synthetic_missing_event'
expect missing_from_table "$OUT" 'event-topics: add a `<symbol>|<event_kind>|<category>` row for each.'
expect missing_from_table "$OUT" "$FAILED_FOOTER"
reject missing_from_table "$OUT" 'lists symbols no longer emitted'
reject missing_from_table "$OUT" 'duplicate event topics derived'
reject missing_from_table "$OUT" 'duplicate TOPIC_TABLE rows'
reject missing_from_table "$OUT" 'event-topics: OK — '

# ── 4. Stale TOPIC_TABLE row ────────────────────────────────────────────────
DIR="$(make_tree stale_table_row)"
append_topic_row "$DIR/scripts/event_indexer.sh" 'synthetic_stale_event|synthetic_stale|admin'
run_case stale_table_row "$DIR" 1
expect stale_table_row "$OUT" 'event-topics: TOPIC_TABLE in scripts/event_indexer.sh lists symbols no longer emitted by src/events.rs:'
expect stale_table_row "$OUT" '  synthetic_stale_event'
expect stale_table_row "$OUT" "$FAILED_FOOTER"
reject stale_table_row "$OUT" 'absent from TOPIC_TABLE'
reject stale_table_row "$OUT" 'duplicate event topics derived'
reject stale_table_row "$OUT" 'duplicate TOPIC_TABLE rows'
reject stale_table_row "$OUT" 'event-topics: OK — '

# ── 5. Two structs colliding on one derived symbol (Issue #794 format) ──────
# Leading-char case is dropped from the derivation (no underscore at position 1
# whether upper- or lower-case), so "FooEvent" and "fooEvent" both derive to
# "foo_event" — a real collision shape. Adding `foo_event` to TOPIC_TABLE
# isolates the collision check so missing/stale messages do not fire alongside.
DIR="$(make_tree topic_collision)"
FOO_LINE=$(( $(wc -l < "$DIR/src/events.rs" | tr -d ' ') + 2 ))
LOWER_FOO_LINE=$(( FOO_LINE + 4 ))
cat >> "$DIR/src/events.rs" <<'EOF'

pub struct FooEvent {
    pub x: u32,
}

pub struct fooEvent {
    pub y: u32,
}
EOF
append_topic_row "$DIR/scripts/event_indexer.sh" 'foo_event|foo|registry'
run_case topic_collision "$DIR" 1
expect topic_collision "$OUT" 'event-topics: duplicate event topics derived from src/events.rs (two structs map to the same topic):'
expect topic_collision "$OUT" 'topic "foo_event"'
expect topic_collision "$OUT" "FooEvent (src/events.rs:$FOO_LINE)"
expect topic_collision "$OUT" "fooEvent (src/events.rs:$LOWER_FOO_LINE)"
expect topic_collision "$OUT" 'event-topics: rename one of the colliding structs so their snake_case names differ.'
expect topic_collision "$OUT" "$FAILED_FOOTER"
reject topic_collision "$OUT" 'absent from TOPIC_TABLE'
reject topic_collision "$OUT" 'lists symbols no longer emitted'
reject topic_collision "$OUT" 'duplicate TOPIC_TABLE rows'
reject topic_collision "$OUT" 'event-topics: OK — '

# ── 6. Duplicate TOPIC_TABLE row ────────────────────────────────────────────
DIR="$(make_tree duplicate_table_row)"
append_topic_row "$DIR/scripts/event_indexer.sh" 'registered_event|registered|registry'
run_case duplicate_table_row "$DIR" 1
expect duplicate_table_row "$OUT" 'event-topics: duplicate TOPIC_TABLE rows: registered_event'
expect duplicate_table_row "$OUT" "$FAILED_FOOTER"
reject duplicate_table_row "$OUT" 'absent from TOPIC_TABLE'
reject duplicate_table_row "$OUT" 'lists symbols no longer emitted'
reject duplicate_table_row "$OUT" 'duplicate event topics derived'
reject duplicate_table_row "$OUT" 'event-topics: OK — '

# ── 7. Empty / unparseable src/events.rs ────────────────────────────────────
DIR="$(make_tree empty_events_rs)"
cat > "$DIR/src/events.rs" <<'EOF'
// Intentionally contains no `pub struct ...Event` declarations.
EOF
run_case empty_events_rs "$DIR" 1
expect empty_events_rs "$OUT" 'event-topics: no event structs found in src/events.rs — has the file moved?'
reject empty_events_rs "$OUT" 'event-topics: OK — '

# ── 8. Malformed / missing TOPIC_TABLE in scripts/event_indexer.sh ──────────
DIR="$(make_tree missing_topic_table)"
cat > "$DIR/scripts/event_indexer.sh" <<'EOF'
#!/usr/bin/env bash
# Intentionally omits TOPIC_TABLE.
exit 0
EOF
if command -v chmod >/dev/null 2>&1; then
  chmod +x "$DIR/scripts/event_indexer.sh"
fi
run_case missing_topic_table "$DIR" 1
expect missing_topic_table "$OUT" 'event-topics: could not parse TOPIC_TABLE out of scripts/event_indexer.sh'
reject missing_topic_table "$OUT" 'event-topics: OK — '

if (( FAILED )); then
  printf 'test_check_event_topics_message: FAILED\n' >&2
  exit 1
fi

printf 'test_check_event_topics_message: OK — 8 cases, %d assertions passed\n' "$PASSED"
