#!/usr/bin/env python3
"""Offline regression tests for payout_allowlist.py (Issue #990)."""

from __future__ import annotations

import csv
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

SCRIPT_DIR = Path(__file__).resolve().parent
sys.path.insert(0, str(SCRIPT_DIR))

import payout_allowlist
from trustbridge_client import RegistryPage, TrustBridgeClient


VALID_A = "G" + "A" * 55
VALID_B = "G" + "B" * 55


def record(username, payout=VALID_A, verified=True, is_bot=False):
    return SimpleNamespace(
        github_username=username,
        payout_address=payout,
        stellar_address=VALID_B,
        verified=verified,
        registered_at=123,
        is_bot=is_bot,
    )


class PayoutAllowlistTests(unittest.TestCase):
    def run_export(self, records, *options):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / "allowlist.csv"
            fake_client = SimpleNamespace(iter_public_records=lambda _limit: iter(records))
            argv = [
                "payout_allowlist.py",
                "--contract", "C" + "A" * 55,
                "--source", "offline-test",
                "--output", str(output),
                *options,
            ]
            with patch.object(sys, "argv", argv), patch.object(
                payout_allowlist, "TrustBridgeClient", return_value=fake_client
            ):
                self.assertEqual(payout_allowlist.main(), 0)
            with output.open(encoding="utf-8", newline="") as handle:
                return list(csv.DictReader(handle))

    def test_verified_only_excludes_unverified_and_expired_verifications(self):
        rows = self.run_export(
            [
                record("current-verified", verified=True),
                record("never-verified", verified=False),
                # The contract exposes an expired verification as verified=false.
                record("expired-verification", verified=False),
            ]
        )
        self.assertEqual([row["github_username"] for row in rows], ["current-verified"])

    def test_pagination_yields_every_page_and_stops_at_terminal_page(self):
        client = TrustBridgeClient.__new__(TrustBridgeClient)
        pages = {
            "0": RegistryPage([record("alice")], None, "opaque-page-2", 3, True),
            "opaque-page-2": RegistryPage([record("bob")], None, "opaque-page-3", 3, True),
            "opaque-page-3": RegistryPage([record("carol")], None, None, 3, False),
        }
        requested = []

        def get_page(cursor, _limit):
            requested.append(str(cursor))
            return pages[str(cursor)]

        client.get_public_page = get_page
        self.assertEqual(
            [item.github_username for item in client.iter_public_records(2)],
            ["alice", "bob", "carol"],
        )
        self.assertEqual(requested, ["0", "opaque-page-2", "opaque-page-3"])

    def test_duplicate_payout_addresses_keep_each_contributor_row(self):
        rows = self.run_export(
            [record("alice", payout=VALID_A), record("bob", payout=VALID_A)]
        )
        self.assertEqual([row["github_username"] for row in rows], ["alice", "bob"])
        self.assertEqual([row["payout_address"] for row in rows], [VALID_A, VALID_A])

    def test_csv_formula_injection_is_escaped_for_every_string_column(self):
        dangerous = record("=HYPERLINK(\"https://attacker.invalid\")", payout="+cmd|' /C calc'!A0")
        rows = self.run_export([dangerous], "--include-invalid-addresses")
        self.assertEqual(
            rows[0]["github_username"],
            "'=HYPERLINK(\"https://attacker.invalid\")",
        )
        self.assertEqual(rows[0]["payout_address"], "'+cmd|' /C calc'!A0")
        self.assertEqual(rows[0]["stellar_address"], VALID_B)

    def test_safe_csv_cell_returns_non_formula_values_unchanged(self):
        self.assertEqual(payout_allowlist.safe_csv_cell("alice"), "alice")
        self.assertEqual(payout_allowlist.safe_csv_cell(VALID_A), VALID_A)
        self.assertEqual(payout_allowlist.safe_csv_cell(123), 123)
        self.assertEqual(payout_allowlist.safe_csv_cell("=SUM(A1)"), "'=SUM(A1)")

    def test_full_payout_row_round_trips_byte_for_byte(self):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / "allowlist.csv"
            fake_client = SimpleNamespace(
                iter_public_records=lambda _limit: iter([record("alice", payout=VALID_A)])
            )
            argv = [
                "payout_allowlist.py",
                "--contract", "C" + "A" * 55,
                "--source", "offline-test",
                "--output", str(output),
            ]
            with patch.object(sys, "argv", argv), patch.object(
                payout_allowlist, "TrustBridgeClient", return_value=fake_client
            ):
                self.assertEqual(payout_allowlist.main(), 0)
            expected = (
                "github_username,payout_address,stellar_address,verified,registered_at\r\n"
                f"alice,{VALID_A},{VALID_B},true,123\r\n"
            )
            self.assertEqual(output.read_bytes(), expected.encode("utf-8"))

    def test_bot_and_invalid_address_filters_remain_opt_in(self):
        rows = self.run_export(
            [
                record("bot", is_bot=True),
                record("bad-address", payout="not-a-stellar-address"),
                record("eligible"),
            ]
        )
        self.assertEqual([row["github_username"] for row in rows], ["eligible"])

    def test_leading_whitespace_before_formula_is_still_escaped(self):
        self.assertEqual(payout_allowlist.safe_csv_cell("  @SUM(A1)"), "'  @SUM(A1)")
        self.assertEqual(payout_allowlist.safe_csv_cell("-1+1"), "'-1+1")
        self.assertEqual(payout_allowlist.safe_csv_cell("a=b"), "a=b")

    def test_skip_rules_count_each_record_once_in_documented_order(self):
        with patch("builtins.print") as printed:
            rows = self.run_export(
                [
                    record("unverified-bot", verified=False, is_bot=True),
                    record("bot-bad-address", payout="bad", is_bot=True),
                    record("bad-address", payout="bad"),
                    record("eligible"),
                ]
            )
        self.assertEqual([row["github_username"] for row in rows], ["eligible"])
        summary = printed.call_args[0][0]
        self.assertIn(
            "(scanned 4, skipped 1 unverified, 1 bot, 1 invalid-address)", summary
        )


class PayoutAllowlistDocsTests(unittest.TestCase):
    """docs/ADMIN_RUNBOOK.md must describe the CSV the script writes (Issue #1093)."""

    RUNBOOK = SCRIPT_DIR.parent / "docs" / "ADMIN_RUNBOOK.md"

    def setUp(self):
        self.text = self.RUNBOOK.read_text(encoding="utf-8")

    def test_runbook_lists_columns_in_script_order(self):
        self.assertIn(",".join(payout_allowlist.COLUMNS), self.text)
        table_order = [
            column for column in payout_allowlist.COLUMNS
            if f"| `{column}` |" in self.text
        ]
        self.assertEqual(table_order, payout_allowlist.COLUMNS)
        positions = [self.text.index(f"| `{column}` |") for column in payout_allowlist.COLUMNS]
        self.assertEqual(positions, sorted(positions))

    def test_runbook_documents_every_opt_in_flag(self):
        for flag in ("--include-unverified", "--include-bots", "--include-invalid-addresses"):
            self.assertIn(flag, self.text)

    def test_runbook_documents_formula_escape_characters(self):
        self.assertIn("`=`, `+`, `-` or `@`", self.text)
        self.assertIn("leading `'`", self.text)


if __name__ == "__main__":
    unittest.main(verbosity=2)
