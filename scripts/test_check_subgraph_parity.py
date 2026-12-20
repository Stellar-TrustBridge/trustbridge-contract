#!/usr/bin/env python3
"""Offline regression tests for check_subgraph_parity.py (Issue #1053)."""

from __future__ import annotations

import sys
import unittest
from pathlib import Path
from unittest.mock import patch

SCRIPT_DIR = Path(__file__).resolve().parent
sys.path.insert(0, str(SCRIPT_DIR))

import check_subgraph_parity


def build_texts() -> dict[str, str]:
    """A minimal, internally consistent set of the five parity sources."""
    events = (
        "#[contractevent]\n"
        "#[derive(Clone, Debug, Eq, PartialEq)]\n"
        "pub struct RegisteredEvent {\n"
        "    #[topic]\n"
        "    pub github_username: String,\n"
        "    pub stellar_address: Address,\n"
        "    pub timestamp: u64,\n"
        "}\n"
        "\n"
        "#[contractevent]\n"
        "#[derive(Clone, Debug, Eq, PartialEq)]\n"
        "pub struct PausedEvent {\n"
        "    pub timestamp: u64,\n"
        "}\n"
    )
    schema = (
        "type RegisteredEvent @entity(immutable: true) {\n"
        "  id: ID!\n"
        "  githubUsername: String!\n"
        "  stellarAddress: Bytes!\n"
        "  timestamp: BigInt!\n"
        "}\n"
    )
    readme = (
        "## Event → entity mapping\n"
        "\n"
        "| Contract event | Topic symbol | Payload fields (from `src/events.rs`) | Entity |\n"
        "|---|---|---|---|\n"
        "| `RegisteredEvent` | `registered_event` | `github_username` (topic), `stellar_address`, `timestamp` | `RegisteredEvent` |\n"
        "\n"
        "## Explicit subgraph event waivers (Issue #600)\n"
        "\n"
        "| Waived topic | Reason |\n"
        "|---|---|\n"
        "| `paused_event` | Operational administration telemetry |\n"
    )
    indexer = (
        'TOPIC_TABLE="$(cat <<\'TOPICS\'\n'
        "registered_event|registered|registry\n"
        "paused_event|paused|admin\n"
        "TOPICS\n"
        ')"\n'
    )
    indexing = (
        "| Topic symbol | `event_kind` | `category` | Subgraph |\n"
        "|---|---|---|---|\n"
        "| `registered_event` | `registered` | `registry` | `RegisteredEvent` |\n"
        "| `paused_event` | `paused` | `admin` | waived |\n"
    )
    return {
        "events": events,
        "schema": schema,
        "readme": readme,
        "indexer": indexer,
        "indexing": indexing,
    }


class SubgraphParityTests(unittest.TestCase):
    def test_matching_events_and_schema_pass(self):
        errors, stats = check_subgraph_parity.collect_errors(build_texts())
        self.assertEqual(errors, [])
        self.assertEqual(stats["topics"], 2)
        self.assertEqual(stats["mappings"], 1)
        self.assertEqual(stats["waivers"], 1)
        self.assertEqual(stats["indexing_rows"], 2)

    def test_event_missing_from_schema_is_reported(self):
        texts = build_texts()
        texts["schema"] = texts["schema"].replace(
            "type RegisteredEvent @entity(immutable: true) {",
            "type OtherEvent @entity(immutable: true) {",
        )
        errors, _ = check_subgraph_parity.collect_errors(texts)
        self.assertTrue(
            any("registered_event" in e and "Graph @entity" in e for e in errors),
            errors,
        )

    def test_field_type_mismatch_is_reported(self):
        texts = build_texts()
        texts["schema"] = texts["schema"].replace(
            "  timestamp: BigInt!", "  timestamp: String!"
        )
        errors, _ = check_subgraph_parity.collect_errors(texts)
        self.assertTrue(
            any("timestamp" in e and "BigInt" in e for e in errors),
            errors,
        )

    def test_renamed_field_is_reported(self):
        texts = build_texts()
        texts["schema"] = texts["schema"].replace(
            "  githubUsername: String!", "  githubHandle: String!"
        )
        errors, _ = check_subgraph_parity.collect_errors(texts)
        self.assertTrue(
            any("githubUsername" in e or "githubHandle" in e for e in errors),
            errors,
        )

    def test_unreadable_input_file_is_reported(self):
        with patch.object(
            check_subgraph_parity.Path,
            "read_text",
            side_effect=OSError("permission denied"),
        ):
            with self.assertRaises(OSError):
                check_subgraph_parity.load_sources()


if __name__ == "__main__":
    unittest.main()
