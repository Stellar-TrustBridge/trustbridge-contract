#!/usr/bin/env bash
# Export the full contributor registry to a JSON file for backups, dashboard
# migrations, and audit snapshots (Issue #132).
#
# Usage:
#   CONTRACT_ID=C... SOURCE=admin NETWORK=testnet ./scripts/export_registry.sh
#   CONTRACT_ID=C... SOURCE=admin NETWORK=testnet OUTPUT_FILE=out.json ./scripts/export_registry.sh
#
# Environment variables:
#   CONTRACT_ID  — deployed contract ID (required)
#   SOURCE       — Stellar CLI identity of the contract admin (required).
#                  get_registered_paginated is admin-gated, so SOURCE must
#                  sign as the address that called `initialize`.
#   NETWORK      — testnet | mainnet | futurenet (default: testnet)
#   OUTPUT_FILE  — path to write the export JSON (default: registry-export-<network>.json)
#   PAGE_LIMIT   — records requested per page (default: 100, the contract's MAX_PAGE_LIMIT)
#
# Output schema (see docs/DEPLOYMENT.md#registry-export--import):
#   {
#     "schema_version": 1,
#     "contract_id": "C...",
#     "network": "testnet",
#     "exported_at": "2026-01-01T00:00:00Z",
#     "count": 2,
#     "records": [
#       { "github_username": "octocat", "stellar_address": "G...",
#         "verified": true, "registered_at": 1732800000 }
#     ]
#   }

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

# This wrapper is the operator entry point; scripts/export_registry.py is the
# single export implementation, so the shell and Python paths cannot drift
# into two different backups (Issue #1088). The wrapper only runs the
# documented preflight checks (docs/DEPLOYMENT.md#registry-export--import)
# before handing off. CONTRACT_ID / SOURCE validation stays in the Python
# exporter so `--contract` / `--source` flags keep working.
STELLAR="${STELLAR:-stellar}"

if ! command -v python3 >/dev/null 2>&1; then
  echo "ERROR: python3 is required to run the registry exporter (scripts/export_registry.py)." >&2
  exit 1
fi

if ! command -v "$STELLAR" >/dev/null 2>&1; then
  echo "ERROR: Stellar CLI ('$STELLAR') not found on PATH." >&2
  exit 1
fi

# jq is part of the documented export toolchain: the written file is checked
# with `make check-export-layout` and consumed by validate_registry.sh, both
# of which need jq. Fail before any RPC call rather than after a full export.
if ! command -v jq >/dev/null 2>&1; then
  echo "ERROR: jq is required to verify and validate the export JSON (install jq, then re-run)." >&2
  exit 1
fi

exec python3 "$ROOT/scripts/export_registry.py" "$@"
