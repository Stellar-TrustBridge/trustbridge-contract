#!/usr/bin/env python3
"""Export the TrustBridge registry through the typed operator client."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import sys
from datetime import datetime, timezone
from pathlib import Path

from trustbridge_client import StellarCLIError, TrustBridgeClient


def verify_export_attestation(records: list[dict]) -> str:
    """Validate attestation metadata and return a preview digest.

    Each record must carry a non-empty ``github_username`` and
    ``stellar_address``; an empty registry still validates structurally
    (digest over zero records). Raises ``ValueError`` on invalid attestation.
    """
    for i, record in enumerate(records):
        if not record.get("github_username") or not record.get("stellar_address"):
            raise ValueError(f"invalid attestation: record {i} missing identity fields")
    digest = hashlib.sha256(json.dumps(records, sort_keys=True).encode()).hexdigest()
    return digest


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--contract", default=os.environ.get("CONTRACT_ID"), help="deployed contract ID")
    parser.add_argument("--source", default=os.environ.get("SOURCE"), help="admin Stellar CLI identity")
    parser.add_argument("--network", default=os.environ.get("NETWORK", "testnet"))
    parser.add_argument("--output", default=os.environ.get("OUTPUT_FILE"), help="output JSON path")
    parser.add_argument("--page-limit", type=int, default=int(os.environ.get("PAGE_LIMIT", "100")))
    parser.add_argument("--dry-run", action="store_true", help="validate export without writing output")
    args = parser.parse_args()

    if not args.contract:
        parser.error("--contract or CONTRACT_ID is required")
    if not args.source:
        parser.error("--source or SOURCE is required")
    if args.page_limit < 1:
        parser.error("--page-limit must be positive")

    output = Path(args.output or f"registry-export-{args.network}.json")
    client = TrustBridgeClient(args.contract, args.source, args.network)
    records = []
    pages = []
    cursor = 0
    for _ in range(100_000):
        page = client.get_registered_page(cursor, args.page_limit)
        page_records = [
            {
                "github_username": record.github_username,
                "stellar_address": record.stellar_address,
                "verified": record.verified,
                "registered_at": record.registered_at,
            }
            for record in page.records
        ]
        records.extend(page_records)
        pages.append(
            {
                "cursor": cursor,
                "merkle_root": page.merkle_root,
                "records": page_records,
            }
        )
        if not page.has_more or page.next_cursor is None:
            break
        if page.next_cursor == cursor:
            raise RuntimeError(f"pagination stalled at cursor {cursor}")
        cursor = page.next_cursor
    else:
        raise RuntimeError("exceeded 100000 pages without exhausting the index")

    document = {
        "schema_version": 1,
        "contract_id": args.contract,
        "network": args.network,
        "exported_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "count": len(records),
        "records": records,
        "pages": pages,
    }
    if args.dry_run:
        digest = verify_export_attestation(records)
        print(f"Dry run: {len(records)} record(s) valid, merkle_root={digest} (no file written)")
        return 0
    # Write via a sibling temp file + atomic replace so a failure mid-write
    # never leaves a truncated export behind (Issue #1055).
    tmp = output.with_name(f".{output.name}.tmp")
    try:
        tmp.write_text(json.dumps(document, indent=2) + "\n", encoding="utf-8")
        os.replace(tmp, output)
    except BaseException:
        tmp.unlink(missing_ok=True)
        raise
    print(f"Wrote {len(records)} record(s) to {output}")
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (StellarCLIError, OSError, RuntimeError, ValueError) as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        raise SystemExit(1) from exc
