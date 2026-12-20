#!/usr/bin/env python3
"""Stdlib-only unit tests for scripts/generate_abi_json.py."""

import importlib.util
import json
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "generate_abi_json.py"
_spec = importlib.util.spec_from_file_location("generate_abi_json", SCRIPT)
abi = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(abi)


class ArityTests(unittest.TestCase):
    def test_zero_params(self):
        self.assertEqual(abi.arity_from_signature("foo() -> u32"), 0)

    def test_simple_params(self):
        self.assertEqual(abi.arity_from_signature("bar(a: Address, b: String) -> ()"), 2)

    def test_generics_and_nested_brackets(self):
        sig = "page(cursor: Option<u32>, limit: Vec<Address>, m: Map<Address, Vec<u32>>) -> ExportPage"
        self.assertEqual(abi.arity_from_signature(sig), 3)

    def test_option_and_result_returns(self):
        self.assertEqual(abi.arity_from_signature("get_staged() -> Option<StagedWasm>"), 0)
        self.assertEqual(
            abi.arity_from_signature("stage_wasm(caller: Address, wasm_hash: BytesN<32>) -> Result<(), ContractError>"),
            2,
        )

    def test_missing_parens_raises(self):
        with self.assertRaises(ValueError):
            abi.arity_from_signature("no_parens -> u32")

    def test_unbalanced_parens_raises(self):
        with self.assertRaises(ValueError):
            abi.arity_from_signature("broken(a: u32 -> u32")


class PublicEntrypointTests(unittest.TestCase):
    def test_excludes_internals_and_test_names(self):
        self.assertFalse(abi.is_public_entrypoint("_hidden"))
        self.assertFalse(abi.is_public_entrypoint("test_only"))
        self.assertFalse(abi.is_public_entrypoint("foo_test_bar"))
        self.assertFalse(abi.is_public_entrypoint("bar_test"))
        self.assertTrue(abi.is_public_entrypoint("get_staged"))

    def test_deterministic_ordering(self):
        shuffled = [
            {"name": "b", "signature": "b(x: u32) -> ()"},
            {"name": "a", "signature": "a() -> ()"},
            {"name": "a", "signature": "a(x: u32) -> ()"},
        ]
        expected = [
            {"name": "a", "arity": 0},
            {"name": "a", "arity": 1},
            {"name": "b", "arity": 1},
        ]
        self.assertEqual(abi.public_entrypoints(shuffled), expected)
        self.assertEqual(abi.public_entrypoints(list(reversed(shuffled))), expected)


class ParseFunctionsTests(unittest.TestCase):
    def test_parses_signatures_and_dedupes(self):
        lines = [
            "## Functions",
            "### `get_staged() -> Option<StagedWasm>`",
            "### `get_staged() -> Option<StagedWasm>`",
            "### `stage_wasm(caller: Address, wasm_hash: BytesN<32>) -> Result<(), ContractError>`",
            "## Events",
            "### `ignored() -> u32`",
        ]
        self.assertEqual(
            abi.parse_functions(lines),
            [
                {"name": "get_staged", "signature": "get_staged() -> Option<StagedWasm>"},
                {
                    "name": "stage_wasm",
                    "signature": "stage_wasm(caller: Address, wasm_hash: BytesN<32>) -> Result<(), ContractError>",
                },
            ],
        )

    def test_ignores_headings_without_arrow(self):
        lines = ["## Functions", "### `not_a_signature`", "### `also_not(x: u32)`"]
        self.assertEqual(abi.parse_functions(lines), [])


class ParseErrorsTests(unittest.TestCase):
    def test_parses_error_table(self):
        lines = [
            "### ContractError (u32 discriminant)",
            "| 1 | `NotAuthorized` | caller is not admin |",
            "| 2 | `NotFound` | record missing |",
            "### Next Section",
            "| 3 | `Ignored` | outside table |",
        ]
        self.assertEqual(
            abi.parse_errors(lines),
            [
                {"code": 1, "name": "NotAuthorized", "description": "caller is not admin"},
                {"code": 2, "name": "NotFound", "description": "record missing"},
            ],
        )


class ParseEventsTests(unittest.TestCase):
    def test_parses_topics_and_data(self):
        lines = [
            "## Events",
            "### RegisteredEvent",
            "topics: [\"reg\", \"user\"]",
            "data: {address: Address}",
            "## Next",
        ]
        self.assertEqual(
            abi.parse_events(lines),
            [{"name": "RegisteredEvent", "topics": ["\"reg\"", "\"user\""], "data": "{address: Address}"}],
        )


class RenderTests(unittest.TestCase):
    def test_render_is_deterministic_and_ascii(self):
        doc = {"schema_version": 1, "source": "docs/ABI.md", "functions": [], "errors": [], "events": []}
        first = abi.render(doc)
        second = abi.render(doc)
        self.assertEqual(first, second)
        self.assertTrue(first.endswith("\n"))
        self.assertEqual(json.loads(first), doc)
        self.assertTrue(first.isascii())


if __name__ == "__main__":
    unittest.main()
