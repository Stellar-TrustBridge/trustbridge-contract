#!/usr/bin/env python3
"""Offline CLI regression tests for verify_merkle_export.py (Issue #989)."""

from __future__ import annotations

import copy
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
VERIFIER = ROOT / "scripts" / "verify_merkle_export.py"
FIXTURE = ROOT / "scripts" / "testdata" / "merkle-export-fixture.json"


class VerifyMerkleExportTests(unittest.TestCase):
    def run_document(self, document):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "export.json"
            path.write_text(json.dumps(document), encoding="utf-8")
            return subprocess.run(
                [sys.executable, str(VERIFIER), str(path)],
                text=True,
                capture_output=True,
                check=False,
            )

    def setUp(self):
        self.document = json.loads(FIXTURE.read_text(encoding="utf-8"))

    def test_committed_export_fixture_passes(self):
        result = subprocess.run(
            [sys.executable, str(VERIFIER), str(FIXTURE)],
            text=True,
            capture_output=True,
            check=False,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("Verified 2 page(s), 4 record(s)", result.stdout)

    def test_tampered_leaf_fails_with_clear_merkle_error(self):
        document = copy.deepcopy(self.document)
        document["pages"][0]["records"][0]["github_username"] = "mallory"
        document["records"][0]["github_username"] = "mallory"
        result = self.run_document(document)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("Merkle root mismatch", result.stderr)

    def test_reordered_pages_fail(self):
        document = copy.deepcopy(self.document)
        document["pages"].reverse()
        result = self.run_document(document)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("out of order or incomplete", result.stderr)

    def test_missing_page_fails(self):
        document = copy.deepcopy(self.document)
        document["pages"].pop(0)
        result = self.run_document(document)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("out of order or incomplete", result.stderr)


if __name__ == "__main__":
    unittest.main(verbosity=2)
