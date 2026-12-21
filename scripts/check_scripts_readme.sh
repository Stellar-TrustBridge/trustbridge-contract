#!/usr/bin/env bash
# Script inventory check (Issue #1089).
#
# Every top-level `scripts/*.sh` and `scripts/*.py` must be listed in
# scripts/README.md by its file name in backticks (for example
# `dr_test.sh`), so operators reaching for a script during an incident find
# its purpose, make target, tools, network, and side effects documented.
#
# Usage: ./scripts/check_scripts_readme.sh [SCRIPTS_DIR] [README]
#   SCRIPTS_DIR defaults to scripts/, README to <SCRIPTS_DIR>/README.md.
#   Both overrides exist so scripts/test_check_scripts_readme.sh can point the
#   check at fixture directories.
#
# Exit status: 0 every script listed, 1 one or more scripts unlisted,
#              2 usage error (missing directory/README, no scripts found).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SCRIPTS_DIR="${1:-$ROOT/scripts}"
README="${2:-$SCRIPTS_DIR/README.md}"

if [[ ! -d "$SCRIPTS_DIR" ]]; then
  echo "ERROR: scripts directory not found: $SCRIPTS_DIR" >&2
  exit 2
fi
if [[ ! -f "$README" ]]; then
  echo "ERROR: README not found: $README" >&2
  exit 2
fi

count=0
missing=0
shopt -s nullglob
for path in "$SCRIPTS_DIR"/*.sh "$SCRIPTS_DIR"/*.py; do
  name="$(basename "$path")"
  count=$((count + 1))
  # Match the opening backtick + exact name so `export_registry.py --dry-run`
  # counts, but `foo.sh` does not satisfy `bar_foo.sh`.
  if ! grep -qF "\`$name" "$README"; then
    echo "MISSING: $name is not listed in $README" >&2
    missing=$((missing + 1))
  fi
done

if [[ "$count" -eq 0 ]]; then
  echo "ERROR: no *.sh or *.py scripts found in $SCRIPTS_DIR (wrong directory?)" >&2
  exit 2
fi

if [[ "$missing" -gt 0 ]]; then
  echo "FAIL: ${missing} script(s) missing from $README — add a row with purpose, make target, tools, network, and writes." >&2
  exit 1
fi

echo "OK: all ${count} script(s) in ${SCRIPTS_DIR#"$ROOT"/}/ are listed in ${README#"$ROOT"/}"
