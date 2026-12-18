#!/usr/bin/env python3
"""Regression tests for the TrustBridge client's Stellar CLI boundary."""

from __future__ import annotations

import os
import tempfile
import textwrap
import unittest
from pathlib import Path
from unittest.mock import patch

from trustbridge_client import StellarCLIError, TrustBridgeClient


FAKE_STELLAR = """\
#!/usr/bin/env python3
import json
import os
import sys
import time

mode = os.environ["FAKE_STELLAR_MODE"]
if mode == "exit":
    print("connection refused " + " ".join(sys.argv[1:]), file=sys.stderr)
    raise SystemExit(7)
if mode == "invalid_json":
    print(sys.argv[-1])
elif mode == "timeout":
    print(sys.argv[-1], file=sys.stderr, flush=True)
    time.sleep(10)
elif mode == "success":
    print(json.dumps({"total": 12, "verified": 9}))
"""


class TrustBridgeClientCLITest(unittest.TestCase):
    def setUp(self) -> None:
        self.temp_dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp_dir.cleanup)
        bin_dir = Path(self.temp_dir.name)
        fake_stellar = bin_dir / "stellar"
        fake_stellar.write_text(textwrap.dedent(FAKE_STELLAR), encoding="utf-8")
        fake_stellar.chmod(0o755)
        self.path = f"{bin_dir}{os.pathsep}{os.environ.get('PATH', '')}"
        self.secrets = ("contract-secret", "source-secret", "argument-secret")

    def invoke_with_mode(self, mode: str, *, timeout_seconds: float = 1.0):
        client = TrustBridgeClient(
            self.secrets[0],
            self.secrets[1],
            timeout_seconds=timeout_seconds,
        )
        with patch.dict(
            os.environ,
            {
                "PATH": self.path,
                "STELLAR": "stellar",
                "FAKE_STELLAR_MODE": mode,
            },
        ):
            return client._invoke("test_method", ("--api-key", self.secrets[2]))

    def assert_secrets_redacted(self, error: StellarCLIError) -> None:
        message = str(error)
        for secret in self.secrets:
            self.assertNotIn(secret, message)
            self.assertNotIn(secret, error.stderr)
            self.assertNotIn(secret, " ".join(error.command))

    def test_nonzero_exit_is_structured_and_redacts_arguments(self) -> None:
        with self.assertRaises(StellarCLIError) as raised:
            self.invoke_with_mode("exit")

        error = raised.exception
        self.assertEqual(error.reason_code, "cli_exit")
        self.assertEqual(error.returncode, 7)
        self.assertIn("connection refused", str(error))
        self.assertIn("HINT:", str(error))
        self.assert_secrets_redacted(error)

    def test_non_json_stdout_is_structured_and_redacts_arguments(self) -> None:
        with self.assertRaises(StellarCLIError) as raised:
            self.invoke_with_mode("invalid_json")

        error = raised.exception
        self.assertEqual(error.reason_code, "invalid_json")
        self.assertEqual(error.returncode, 0)
        self.assertIn("invalid JSON response", str(error))
        self.assert_secrets_redacted(error)

    def test_timeout_is_structured_and_redacts_arguments(self) -> None:
        with self.assertRaises(StellarCLIError) as raised:
            self.invoke_with_mode("timeout", timeout_seconds=0.1)

        error = raised.exception
        self.assertEqual(error.reason_code, "timeout")
        self.assertEqual(error.returncode, 124)
        self.assertEqual(error.timeout_seconds, 0.1)
        self.assertIn("timed out after 0.1 seconds", str(error))
        self.assert_secrets_redacted(error)

    def test_success_decodes_json(self) -> None:
        self.assertEqual(
            self.invoke_with_mode("success"),
            {"total": 12, "verified": 9},
        )


if __name__ == "__main__":
    unittest.main()
