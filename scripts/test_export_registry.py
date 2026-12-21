#!/usr/bin/env python3
"""Offline regression tests for scripts/export_registry.py (Issue #1055).

Stdlib only. The Stellar CLI/RPC boundary is stubbed by patching
``TrustBridgeClient.get_registered_page`` so no network, CLI, or credentials
are required.
"""

from __future__ import annotations

import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
SCRIPTS = ROOT / "scripts"
if str(SCRIPTS) not in sys.path:
    sys.path.insert(0, str(SCRIPTS))

import export_registry  # noqa: E402
from trustbridge_client import RegistryPage, RegistryRecord, StellarCLIError  # noqa: E402

LAYOUT_GOLDEN = ROOT / "abi" / "export_page.layout.golden"

TOP_LEVEL_ORDER = [
    "schema_version",
    "contract_id",
    "network",
    "exported_at",
    "count",
    "records",
    "pages",
]
RECORD_ORDER = ["github_username", "stellar_address", "verified", "registered_at"]
PAGE_ORDER = ["cursor", "merkle_root", "records"]


def make_record(username: str, address: str, verified: bool = True, registered_at: int = 1732800000):
    return RegistryRecord(
        github_username=username,
        stellar_address=address,
        verified=verified,
        registered_at=registered_at,
    )


def make_page(records, merkle_root="root", next_cursor=None, total=0, has_more=False):
    return RegistryPage(
        records=list(records),
        merkle_root=merkle_root,
        next_cursor=next_cursor,
        total=total,
        has_more=has_more,
    )


class ExportRegistryTests(unittest.TestCase):
    def setUp(self) -> None:
        self.temp_dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp_dir.cleanup)
        self.output = Path(self.temp_dir.name) / "export.json"

    def run_main(self, pages, *, extra_args=()):
        """Run export_registry.main() with get_registered_page stubbed."""
        argv = [
            "export_registry.py",
            "--contract",
            "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
            "--source",
            "admin",
            "--network",
            "testnet",
            "--output",
            str(self.output),
            *extra_args,
        ]
        with patch.object(sys, "argv", argv), patch.object(
            export_registry.TrustBridgeClient,
            "get_registered_page",
            side_effect=pages,
        ) as stub:
            code = export_registry.main()
        return code, stub

    def test_multi_page_export(self):
        pages = [
            make_page(
                [make_record("octocat", "GAAA", True, 1732800000)],
                merkle_root="root-0",
                next_cursor=1,
                total=2,
                has_more=True,
            ),
            make_page(
                [make_record("hubot", "GBBB", False, 1732800001)],
                merkle_root="root-1",
                next_cursor=None,
                total=2,
                has_more=False,
            ),
        ]
        code, stub = self.run_main(pages)
        self.assertEqual(code, 0)
        self.assertEqual(stub.call_count, 2)
        self.assertEqual(stub.call_args_list[0].args, (0, 100))
        self.assertEqual(stub.call_args_list[1].args, (1, 100))

        document = json.loads(self.output.read_text(encoding="utf-8"))
        self.assertEqual(document["count"], 2)
        self.assertEqual([r["github_username"] for r in document["records"]], ["octocat", "hubot"])
        self.assertEqual(len(document["pages"]), 2)
        self.assertEqual(document["pages"][0]["cursor"], 0)
        self.assertEqual(document["pages"][1]["cursor"], 1)
        self.assertEqual(document["pages"][0]["merkle_root"], "root-0")

    def test_empty_registry(self):
        pages = [make_page([], merkle_root="empty-root", next_cursor=None, total=0, has_more=False)]
        code, stub = self.run_main(pages)
        self.assertEqual(code, 0)
        self.assertEqual(stub.call_count, 1)

        document = json.loads(self.output.read_text(encoding="utf-8"))
        self.assertEqual(document["count"], 0)
        self.assertEqual(document["records"], [])
        self.assertEqual(len(document["pages"]), 1)
        self.assertEqual(document["pages"][0]["records"], [])

    def test_mid_export_page_error_leaves_no_partial_file(self):
        pages = [
            make_page(
                [make_record("octocat", "GAAA")],
                merkle_root="root-0",
                next_cursor=1,
                total=2,
                has_more=True,
            ),
            StellarCLIError("RPC connection reset mid-call"),
        ]
        with self.assertRaises(StellarCLIError):
            self.run_main(pages)
        self.assertFalse(self.output.exists())
        leftovers = list(Path(self.temp_dir.name).iterdir())
        self.assertEqual(leftovers, [])

    def test_output_field_order_matches_layout_golden(self):
        golden = LAYOUT_GOLDEN.read_text(encoding="utf-8")
        for field in ("records", "next_cursor", "total", "merkle_root", "has_more"):
            self.assertIn(field, golden)

        pages = [
            make_page(
                [make_record("octocat", "GAAA", True, 1732800000)],
                merkle_root="root-0",
                next_cursor=None,
                total=1,
                has_more=False,
            )
        ]
        code, _ = self.run_main(pages)
        self.assertEqual(code, 0)

        document = json.loads(self.output.read_text(encoding="utf-8"))
        self.assertEqual(list(document.keys()), TOP_LEVEL_ORDER)
        self.assertEqual(list(document["records"][0].keys()), RECORD_ORDER)
        self.assertEqual(list(document["pages"][0].keys()), PAGE_ORDER)
        self.assertEqual(list(document["pages"][0]["records"][0].keys()), RECORD_ORDER)

    def test_json_formatting_is_stable(self):
        pages = [
            make_page(
                [make_record("octocat", "GAAA", True, 1732800000)],
                merkle_root="root-0",
                next_cursor=None,
                total=1,
                has_more=False,
            )
        ]
        code, _ = self.run_main(pages)
        self.assertEqual(code, 0)
        first = self.output.read_text(encoding="utf-8")

        # Re-run with a fixed exported_at to prove byte-for-byte stability.
        with patch.object(export_registry, "datetime") as fake_datetime:
            fake_datetime.now.return_value.strftime.return_value = "2026-01-01T00:00:00Z"
            code, _ = self.run_main(pages)
        self.assertEqual(code, 0)
        second = self.output.read_text(encoding="utf-8")

        self.assertTrue(first.endswith("\n"))
        self.assertEqual(second, second.strip() + "\n")
        self.assertIn('\n  "schema_version": 1,\n', second)
        self.assertIn('\n    "github_username": "octocat",\n', second)

        # Same document, same timestamp -> identical bytes.
        with patch.object(export_registry, "datetime") as fake_datetime:
            fake_datetime.now.return_value.strftime.return_value = "2026-01-01T00:00:00Z"
            code, _ = self.run_main(pages)
        self.assertEqual(code, 0)
        self.assertEqual(self.output.read_text(encoding="utf-8"), second)

    def test_dry_run_writes_nothing(self):
        pages = [make_page([make_record("octocat", "GAAA")], merkle_root="root-0", total=1)]
        code, _ = self.run_main(pages, extra_args=("--dry-run",))
        self.assertEqual(code, 0)
        self.assertFalse(self.output.exists())


if __name__ == "__main__":
    unittest.main(verbosity=2)
