#!/usr/bin/env bash
# Docs index check (Issue #1091).
#
# Every `docs/*.md` file (other than the index itself) must be linked from
# docs/README.md as `](./NAME.md)` or `](NAME.md)`, so contributors can find
# guidance such as SECURITY_POLINRIDER.md before they need it.
#
# Usage: ./scripts/check_docs_index.sh [DOCS_DIR] [INDEX]
#   DOCS_DIR defaults to docs/, INDEX to <DOCS_DIR>/README.md. The overrides
#   exist so scripts/test_check_docs_index.sh can use fixture directories.
#
# Exit status: 0 every doc indexed, 1 one or more docs unindexed,
#              2 usage error (missing directory/index, no docs found).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DOCS_DIR="${1:-$ROOT/docs}"
INDEX="${2:-$DOCS_DIR/README.md}"

if [[ ! -d "$DOCS_DIR" ]]; then
  echo "ERROR: docs directory not found: $DOCS_DIR" >&2
  exit 2
fi
if [[ ! -f "$INDEX" ]]; then
  echo "ERROR: docs index not found: $INDEX" >&2
  exit 2
fi

index_name="$(basename "$INDEX")"
count=0
missing=0
shopt -s nullglob
for path in "$DOCS_DIR"/*.md; do
  name="$(basename "$path")"
  [[ "$name" == "$index_name" && "$path" -ef "$INDEX" ]] && continue
  count=$((count + 1))
  if ! grep -qF "](./$name)" "$INDEX" && ! grep -qF "]($name)" "$INDEX"; then
    echo "MISSING: $name is not linked from $INDEX" >&2
    missing=$((missing + 1))
  fi
done

if [[ "$count" -eq 0 ]]; then
  echo "ERROR: no *.md files found in $DOCS_DIR besides the index (wrong directory?)" >&2
  exit 2
fi

if [[ "$missing" -gt 0 ]]; then
  echo "FAIL: ${missing} doc(s) missing from ${INDEX#"$ROOT"/} — add a row linking ./NAME.md with a one-line description." >&2
  exit 1
fi

echo "OK: all ${count} doc(s) in ${DOCS_DIR#"$ROOT"/}/ are linked from ${INDEX#"$ROOT"/}"
