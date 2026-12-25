# `scripts/`

Operational helper scripts for the TrustBridge registry contract. All are
POSIX-ish `bash`, take configuration from environment variables, keep secrets
out of the repo, and default to **testnet** (never mainnet).

| Script | Purpose |
|---|---|
| `deploy.sh` | Build + deploy + `initialize` a fresh instance. |
| `demo_e2e.sh` | One-shot happy path: register → verify → lookup → export. |
| `event_indexer.sh` | **Reference event indexer** — tails contract events into local JSONL with an on-disk resume cursor (Issue #288) and classifies topic symbols (Issue #399). See below. |
| `check_event_topics.sh` | Fails if the indexer's topic table drifts from `src/events.rs` (using locale-independent `LC_ALL=C` sort/comm), and asserts replay idempotency (Issues #399, #1087). |
| `test_event_indexer.sh` | Golden-tests the mock `getEvents` output and malformed/RPC failure handling. Run with `make test-event-indexer`. |
| `check_error_codes.sh` | Fails if `ContractError` discriminants disagree across the enum, `from_code`, the golden file, and `docs/ABI.md` (Issue #402). |
| `test_check_error_codes.sh` | Self-test for `check_error_codes.sh` against temporary copies: clean tree, renumbered variant, variant missing from the golden, missing `docs/ABI.md` row, duplicate code, and unparseable enum, asserting exit codes and messages (Issue #1086). Run with `make error-codes-test`. |
| `check_fixture_pairing.sh` | Fails if Rust differential fixtures change without a `ts-differential-tests/` update, or the reverse (Issue #577). |
| `export_registry.sh` | Page the admin export into a single registry JSON snapshot. |
| `export_registry.py --dry-run` | Validate export attestation without writing: paginates, verifies identity fields, prints count + merkle root (Issue #637). |
| `trustbridge_client.py` | Shared typed Python client for the export and payout scripts; enforces a subprocess timeout and raises structured `StellarCLIError` failures. |
| `test_trustbridge_client.py` | Offline tests for client success, CLI exit, invalid JSON, timeout, and argument redaction. |
| `verify_merkle_export.py` | Recompute and verify each page's Merkle root from a captured registry export (Issue #718). |
| `test_verify_merkle_export.py` | Offline tests against the committed multi-page export fixture, including tamper, reorder, and omission cases (Issue #989). |
| `payout_allowlist.sh` / `payout_allowlist.py` | Verified-only payout CSV from `get_public_paginated`. Columns, skip rules and opt-in flags, `'` formula escaping, and pre-payout checks: [`docs/ADMIN_RUNBOOK.md`](../docs/ADMIN_RUNBOOK.md#scriptspayout_allowlistsh--verified-only-payout-csv-issue-285--1008) (Issue #1093). |
| `test_payout_allowlist.py` | Offline tests for verified-only filtering, pagination, duplicate payout addresses, bot/address filtering, skip-count summary, CSV formula escaping, byte-for-byte row round-trips, and that the runbook's CSV format matches the script (Issues #990, #1057, #1093). |
| `test_export_registry.py` | Offline tests for `export_registry.py`: multi-page export, empty registry, mid-export page error leaving no partial file, field order vs `abi/export_page.layout.golden`, and stable JSON formatting (Issue #1055). |
| `test_check_fixture_pairing.sh` | Self-test proving the pull-request fixture gate rejects Rust-only fixture changes (Issue #988). |
| `validate_registry.sh` | Diff an export JSON against live on-chain state. |
| `test_validate_registry.sh` | Offline regression test for `validate_registry.sh` using a stub Stellar CLI (happy path, address/verified/missing-on-chain/extra-on-chain mismatches, malformed JSON, and usage errors with exact exit codes and messages). Run with `make test-validate-registry`. |
| Dry-run export validation | `CONTRACT_ID=C... SOURCE=admin python3 scripts/export_registry.py --dry-run` — exits 0 on valid attestation, writes nothing, prints count + merkle root. |
| Offline Merkle verification | `python3 scripts/verify_merkle_export.py registry-export-testnet.json` — no network or signer required; exits non-zero for missing roots, malformed pages, or mismatches. |
| Offline operator regression tests | `make test-payout-allowlist test-verify-merkle-export test-export-registry` — stdlib-only; no Stellar CLI, network, or credentials required. |
| Fixture pairing gate | `make fixture-pairing-self-test fixture-pairing BASE_REF=origin/main` — validates the gate and checks the selected PR base ref. |
| `ttl_keeper.sh` | Walk the index and bump persistent-entry TTLs. |
| `bulk_verify.sh` / `bulk_revoke.sh` | Batched verify / revoke from a username list, with RPC pacing and a mainnet `--yes` / prompt guard. |
| `test_bulk_verify.sh` | Offline regression test for `bulk_verify.sh` using a stub Stellar CLI (happy path, duplicates, unregistered usernames, CLI failures, batching/limit flags, per-username fallback, and the mainnet guard: `--yes`, non-interactive refusal, interactive prompt, and the confirmation audit line). Run with `make test-bulk-verify`. |
| `test_bulk_revoke.sh` | Offline regression test for `bulk_revoke.sh` (validation, happy path, dry-run, error handling, mainnet guard). Run with `make test-bulk-revoke`. |
| `simulate_pause.sh` | Exercise the pause / unpause lifecycle. |
| `simulate_register.sh` | Simulate `register` (`--send=no`) for baseline, max-length, or both (`make simulate-register*`). |
| `test_simulate_register.sh` | Offline regression test for `simulate_register.sh` (validation, mainnet guard, `--send=no`). |
| `futurenet_smoke_test.sh` | End-to-end smoke test against futurenet (`get_health_probes` after init, `get_stats`, `has_record`). |
| `test_futurenet_smoke.sh` | Offline regression test for `futurenet_smoke_test.sh` (dry-run, live ordering, and failure paths). |
| `test_env_example.sh` | Checks `.env.example` documents every operator variable, contains no secret keys, and keeps flag-only settings (`CONTINUE_ON_ERROR`, `CONFIRM`) out of assignments; self-tests its failure paths (Issue #1090). Run with `make test-env-example`. |
| `test_deploy.sh` | Offline tests for `deploy.sh` network guards, mainnet confirmation, missing inputs, strict WASM pin, and contract ID output (Issue #1048). |
| `storage_rent_estimator.py` | Estimate on-chain storage entry counts from `docs/storage-rent-estimator.inputs.v1.json`; warns on `CHUNK_SIZE` drift vs `src/storage.rs` (Issue #290). |


### Script inventory (Issue #1089)

Every top-level `scripts/*.sh` and `scripts/*.py` must be listed in this file
(by name, in backticks). Columns: **`make` target** (`—` means run the script
directly), **tools** beyond `bash`/coreutils, **network** (`none`, `testnet`,
`mainnet`; scripts that refuse mainnet say so), and **writes** (files or
on-chain state the script changes; temp files removed on exit are noted).

| Script | Purpose | `make` target | Tools | Network | Writes |
|---|---|---|---|---|---|
| `check_bench_regression.sh` | Compare `cargo test bench` output (stdin) against `ci/bench-samples.csv`; fails on a >15% regression or a hard CPU/memory cap breach. Exit 0 ok, 1 regression, 2 usage. | `bench-budget-ci` | `awk` (fed by `cargo`) | none | nothing |
| `check_changelog_abi.sh` | Fail when a `docs/ABI.md` function signature changes since `BASE_REVISION` without a `CHANGELOG.md` entry. | `changelog-abi-check BASE_REVISION=<sha>` | `git` | none | nothing |
| `check_export_layout.sh` | Read-only snapshot check of an export JSON's v1 field order, types, and integer widths. Exit 0 ok, 1 mismatch, 2 usage/tool error. | `check-export-layout FILE=<export.json>` | `jq` | none | nothing |
| `check_docs_index.sh` | Fail when a `docs/*.md` file is not linked from `docs/README.md` (Issue #1091). Exit 0 ok, 1 unlinked doc, 2 usage error. | `docs-index-check` | `grep` | none | nothing |
| `check_storage_keys.sh` | Fail if a `Symbol` key in `src/storage.rs` is missing from `docs/STORAGE_KEYS.md`. | `storage-keys-check` | `grep`, `sed` | none | nothing |
| `check_version_parity.sh` | Fail unless `CONTRACT_VERSION` (`src/lib.rs`), `Cargo.toml`, and the top `CHANGELOG.md` heading agree. `VERSION_PARITY_ROOT` points it at fixtures. | `version-parity-check` | `awk` | none | nothing |
| `check_scripts_readme.sh` | Fail when a top-level `scripts/*.sh` / `scripts/*.py` is not listed in this README. Exit 0 ok, 1 unlisted script, 2 usage error. | `scripts-readme-check` | `grep` | none | nothing |
| `dr_test.sh` | Disaster-recovery rehearsal: export then validate a disposable instance (`CONTRACT_ID`, `SOURCE`, `ADMIN_SOURCE`; optional `EXPECTED_COUNT`). | `dr-test` | `stellar`, `python3`, `jq` | testnet / local (refuses mainnet) | temp export under `$TMPDIR`, removed on exit; no on-chain writes |
| `payout_allowlist.sh` | Wrapper for `payout_allowlist.py` with env-var configuration (`CONTRACT_ID`, `NETWORK`, `OUTPUT_FILE`). | `payout-allowlist` | `stellar`, `python3` | testnet or mainnet (read-only calls) | CSV at `OUTPUT_FILE` (default `payout-allowlist-<network>.csv`) |
| `payout_allowlist.py` | Read `get_public_paginated` and write the verified-only payout CSV; never calls a mutating entry point. | `payout-allowlist` | `stellar`, `python3` | testnet or mainnet (read-only calls) | CSV output file |
| `check_subgraph_parity.py` | Check that every contract event topic has a Graph mapping or waiver and appears in the `docs/EVENT_INDEXING.md` topic table. | `subgraph-parity` | `python3` | none | nothing |
| `generate_abi_json.py` | Generate `docs/abi.json` and the public-entrypoint golden from `docs/ABI.md`; `--check` only compares. | `abi` (writes), `abi-entrypoints-golden` (writes), `abi-check` (read-only) | `python3` | none | `docs/abi.json`, `tests/testdata/abi/public_entrypoints.golden.json` (not with `--check`) |
| `test_check_bench_regression.sh` | Threshold-logic tests for `check_bench_regression.sh` (Issue #1049). | `bench-regression-test` | — | none | temp files only |
| `test_check_event_topics_message.sh` | Detection self-tests for `check_event_topics.sh` against temp copies: clean pair, UTF-8 locale independence, missing event, stale row, colliding structs + message format, duplicate row, and empty/malformed inputs (Issues #794, #1087). | `event-topics-test`, `event-topics-message-test` | — | none | temp files only |
| `test_check_export_layout.sh` | Self-test for `check_export_layout.sh`: one matching layout and three failure shapes (Issue #1051). | — | `jq` | none | temp files only |
| `test_check_version_parity.sh` | Tests `check_version_parity.sh` against fixture version files (Issue #1052). | `version-parity-test` | `awk` | none | temp files only |
| `test_check_docs_index.sh` | Self-test for `check_docs_index.sh`: real index passes, unlinked doc, missing index, docs directory without docs. | `docs-index-check` | `grep` | none | temp files only |
| `test_check_scripts_readme.sh` | Self-test for `check_scripts_readme.sh`: real repo passes, unlisted script, missing README, empty scripts directory. | `scripts-readme-check` | `grep` | none | temp files only |
| `test_check_subgraph_parity.py` | Unit tests for `check_subgraph_parity.py` (Issue #1053). | — (`python3 scripts/test_check_subgraph_parity.py`) | `python3` | none | nothing |
| `test_demo_e2e.sh` | Offline happy/failure tests for `demo_e2e.sh` with a stub Stellar CLI. | `test-demo-e2e` | — | none | temp files only |
| `test_dr_test.sh` | Offline tests for `dr_test.sh`: happy path, mainnet refusal, export/validation failures, temp-file cleanup. | — (`bash scripts/test_dr_test.sh`) | `python3`, `jq` | none | temp files only |
| `test_export_registry_sh.sh` | Offline tests for `export_registry.sh` with a stub Stellar CLI: multi-page, empty registry, mid-export RPC error, parity with `export_registry.py`, `jq` / CLI missing (Issue #1088). | `test-export-registry-sh` | `python3`, `jq` | none | temp files only |
| `test_generate_abi_json.py` | Unit tests for `generate_abi_json.py`. | — (`python3 scripts/test_generate_abi_json.py`) | `python3` | none | nothing |
| `test_make_help_storage_targets.sh` | Asserts `make help` lists every CI storage check target. | `storage-help-check` | `make` | none | nothing |
| `test_payout_allowlist.sh` | Tests the `payout-allowlist` make wiring and its missing `CONTRACT_ID` / `NETWORK` refusals (Issue #1008). | — (`bash scripts/test_payout_allowlist.sh`) | `make`, `python3` | none | nothing |
| `test_simulate_pause.sh` | Tests pause rehearsal validation, mainnet guard, and cleanup with a stub Stellar CLI. | `test-simulate-pause` | — | none | temp files only |
| `test_storage_rent_estimator.sh` | Golden-output and invalid-input tests for `storage_rent_estimator.py`. | `storage-rent-estimator` (`storage-rent-estimator-golden` rewrites the golden) | `python3`, `git` | none | `scripts/testdata/storage-rent-estimator.golden.txt` only with `UPDATE_GOLDEN=1` |
| `test_wasm_hash_pin.sh` | Tests `wasm-hash.pin` verification and `WASM_HASH_STRICT` modes against a mock WASM (Issue #759). | `wasm-hash-pin-test` | `make`, `sha256sum` | none | temp files only |

Check this inventory locally (no network):

```bash
make scripts-readme-check
# ok - real scripts/README.md lists every script
# ok - unlisted script is reported
# ok - missing README is a usage error
# ok - empty scripts directory is a usage error
# PASS: check_scripts_readme.sh self-test
# OK: all 58 script(s) in scripts/ are listed in scripts/README.md
```

---

## Environment variables

Operator scripts take configuration from the environment; [`.env.example`](../.env.example)
lists every operator-facing variable with its default, which scripts read it,
and safe values (Issue #1090). Optional settings are commented out there
because some defaults differ per script. Never put a secret key (`S...`) in
`.env`: scripts sign through named Stellar CLI identities.

| Variable | Default | Read by | Notes |
|---|---|---|---|
| `NETWORK` | `testnet` (no default in `bulk_verify.sh` / `bulk_revoke.sh`) | all | Never defaults to `mainnet`; the bulk scripts require it to be set explicitly. |
| `SOURCE` | `default` | all | Stellar CLI identity name. |
| `CONTRACT_ID` | — | all except `deploy.sh` | Required. |
| `ADMIN_SOURCE` | unset | `validate_registry.sh` (optional), `dr_test.sh` (required) | Admin identity for admin-only reads. |
| `STELLAR` | `stellar` | all that call the CLI | CLI binary path. |
| `RPC_URL` | per script: unset (`deploy.sh`), futurenet RPC (`futurenet_smoke_test.sh`), testnet RPC (`event_indexer.sh`) | those three | Must match `NETWORK`. |
| `FRIENDBOT_URL` | `https://friendbot-futurenet.stellar.org` | `futurenet_smoke_test.sh` | |
| `DRY_RUN` | `false` | `futurenet_smoke_test.sh` only | Other scripts use `--dry-run`. |
| `CONFIRM_MAINNET` | unset | `deploy.sh` | Must be `yes` for mainnet. |
| `INIT` | `true` | `deploy.sh` | |
| `WASM_HASH_STRICT` | `0` | `deploy.sh` | `1` fails on a hash mismatch or placeholder pin. |
| `PAGE_LIMIT` | `100` (`dr_test.sh`: `1`) | export, payout, validate, indexer, `dr_test.sh` | `1..100` for contract reads. |
| `OUTPUT_FILE` | `registry-export-<network>.json` / `payout-allowlist-<network>.csv` | export, payout | |
| `BATCH_SIZE` | `25` | `bulk_verify.sh` | Clamped to `1..25`. `ttl_keeper.sh` ignores it (use `--batch-size`). |
| `PACE_MS` | `500` | `bulk_verify.sh` | Raise to 1000–2000 on HTTP 429. |
| `TTL_KEEPER_PAGE_DELAY` | `1` | `ttl_keeper.sh` | Seconds between pages. |
| `POLL_SECONDS` / `MAX_RETRIES` | `5` / `5` | `event_indexer.sh` | See the indexer section below for the rest. |
| `REPORT_FILE` | unset | `validate_registry.sh` | JSON dry-run repair report path. |
| `EXPECTED_COUNT` | unset | `dr_test.sh` | Fails the round-trip on a count mismatch. |

**Flag-only, not environment:** `CONTINUE_ON_ERROR` (`--continue-on-error`) and
`CONFIRM` (`--yes`) in `bulk_verify.sh` / `bulk_revoke.sh`, and `DRY_RUN`
(`--dry-run`) in `bulk_verify.sh`, `bulk_revoke.sh` and `ttl_keeper.sh`, are set
from flags and reset at startup. Exporting `CONTINUE_ON_ERROR=true` does **not**
make a bulk run keep going after a failure.

---

## `demo_e2e.sh` — onboarding happy path

Runs the live contract sequence: pre-flight `get_stats`, register, lookup,
admin verify, paginated admin export, and public paginated export.

```bash
CONTRACT_ID=C... SOURCE=default ADMIN=G... \
E2E_STELLAR_ADDR=G... E2E_GITHUB_USER=demo-user \
make demo-e2e

# Equivalent direct invocation:
CONTRACT_ID=C... SOURCE=default ADMIN=G... \
E2E_STELLAR_ADDR=G... ./scripts/demo_e2e.sh
```

Required inputs: `CONTRACT_ID`, `ADMIN`, and `E2E_STELLAR_ADDR`.
Optional inputs: `SOURCE` (default `default`), `NETWORK` (default `testnet`,
never `mainnet`), `E2E_GITHUB_USER` (default `e2e-demo-user`), and `STELLAR`
(default `stellar`). The Make target also accepts `GITHUB_USER` and
`STELLAR_ADDR` as aliases for the demo script variables.

Offline coverage:

```bash
make test-demo-e2e
# PASS: demo_e2e.sh happy path, required-input failure, mainnet refusal,
#       and lookup failure
```

---

## `event_indexer.sh` — reference event-indexing service

`docs/DASHBOARD_SYNC.md` and `docs/EVENT_INDEXING.md` describe how a dashboard
or indexer should consume TrustBridge events, but until Issue #288 there was no
runnable indexer in the repo — `demo_e2e.sh` is a one-shot and does not tail
anything. This script is the missing reference implementation.

### What it does

1. Calls the Stellar RPC [`getEvents`](https://developers.stellar.org/docs/data/rpc/api-reference/methods/getEvents)
   method on a loop, filtered to one `contractId`.
2. Appends every event as one JSON object per line to
   `.indexer/events-<network>.jsonl`.
3. Writes the RPC pagination cursor to `.indexer/cursor-<network>.json` after
   **every** batch (atomically, via a temp file + `mv`). A restart resumes from
   that cursor — **idempotent restart**.
4. De-duplicates on the RPC event `id` using `.indexer/seen-<network>.txt`, so a
   ledger reorg or an overlapping re-read never appends the same event twice.
5. Handles the empty stream (advances the cursor past empty windows), RPC
   errors (linear backoff, bounded retries), and a pruned/too-old cursor
   (falls back to a cold re-scan).

It is a **reference** indexer for local dev, futurenet, and testnet. It is not
a production hosted indexer: no cloud account, no database, no secrets — all
state is three files under `DATA_DIR`.

### Run it

```bash
# Follow testnet from ~1 day back, forever:
CONTRACT_ID=C... ./scripts/event_indexer.sh

# Drain to head once and exit (cron / CI):
CONTRACT_ID=C... ONESHOT=1 ./scripts/event_indexer.sh

# Local / futurenet RPC, explicit start ledger:
CONTRACT_ID=C... RPC_URL=http://localhost:8000/soroban/rpc \
  START_LEDGER=1 ONESHOT=1 ./scripts/event_indexer.sh

# Offline: replay a canned RPC response, no network:
MOCK_RESPONSE=./scripts/testdata/getEvents.sample.json \
  CONTRACT_ID=C_MOCK ONESHOT=1 ./scripts/event_indexer.sh
```

### Topic classification (Issue #399)

Each indexed event carries three extra fields so a dashboard can filter without
decoding XDR itself:

| Field | Meaning |
|-------|---------|
| `topic_symbol` | The decoded first topic, e.g. `registered_event`. `null` if it could not be decoded. |
| `event_kind` | Stable short name, e.g. `registered`. `unknown` for an unrecognised topic. |
| `category` | Coarse grouping: `registry`, `attest`, `challenge`, `role`, `admin`, `upgrade`, `batch`. |

`#[contractevent]` derives the first topic from the struct name in snake_case,
so `RegisteredEvent` in `src/events.rs` emits topic `registered_event`. The
mapping lives in `TOPIC_TABLE` near the top of `event_indexer.sh`; adding an
event means adding one row.

An unrecognised topic is labelled `unknown` and **still written**. An indexer
pointed at a newer contract must keep recording events it does not recognise —
dropping the stream at the moment an operator most needs it would be the worse
failure. `unknown` rows are the signal to update the table.

`scripts/check_event_topics.sh` fails CI when `TOPIC_TABLE` and
`src/events.rs` fall out of step, and re-runs the indexer over the sample to
assert resume idempotency.

```bash
./scripts/check_event_topics.sh
```

### Verify resume behavior locally

```bash
rm -rf .indexer
MOCK_RESPONSE=./scripts/testdata/getEvents.sample.json CONTRACT_ID=C_MOCK ONESHOT=1 ./scripts/event_indexer.sh
wc -l .indexer/events-testnet.jsonl          # => 10
# Run it again — the cursor on disk is replayed, nothing is double-written:
MOCK_RESPONSE=./scripts/testdata/getEvents.sample.json CONTRACT_ID=C_MOCK ONESHOT=1 ./scripts/event_indexer.sh
wc -l .indexer/events-testnet.jsonl          # => still 10

# What was classified:
jq -r '[.event_kind, .category] | @tsv' .indexer/events-testnet.jsonl
```

The sample covers one event from each category plus a deliberately unknown
topic, so the `unknown` fallback is exercised rather than assumed.

### Environment variables

See the header comment of `event_indexer.sh` for the full list. The common
ones: `CONTRACT_ID` (required), `RPC_URL`, `NETWORK`, `DATA_DIR`,
`START_LEDGER`, `LOOKBACK`, `POLL_SECONDS`, `PAGE_LIMIT`, `ONESHOT`,
`MOCK_RESPONSE`.

### Output schema

Each line of `events-<network>.jsonl`:

```json
{
  "id": "0001000042-0000000001",
  "ledger_sequence": 1000042,
  "ledger_closed_at": "2026-01-15T12:00:05Z",
  "contract_id": "C...",
  "tx_hash": "a1b2c3...",
  "type": "contract",
  "topic": ["<base64 xdr>", "..."],
  "value": "<base64 xdr>",
  "in_successful_contract_call": true,
  "indexed_at": "2026-08-29T00:00:00Z"
}
```

`(ledger_sequence, tx_hash)` plus the decoded topic symbol is the idempotency
key described in `docs/DASHBOARD_SYNC.md`. Topic/value XDR decoding is left to
the consumer (`stellar xdr decode`, or the SDK of your dashboard's language) —
this script is deliberately decode-agnostic so it stays dependency-light.

---

## `storage_rent_estimator.py` — on-chain storage rent estimator

Turns `docs/storage-rent-estimator.inputs.v1.json` (spec: `docs/STORAGE_RENT_ESTIMATOR.md`)
into concrete entry counts so you do not have to reverse-engineer the docs.

```bash
# Persistent + instance entry counts for 250 contributors, 3 role holders:
python3 scripts/storage_rent_estimator.py --users 250 --roles 3 --lastact 100

python3 scripts/storage_rent_estimator.py --users 1000 --json
```

The estimator is a pure function over the versioned JSON: it counts entries
only (XLM conversion needs operator-supplied `network_rent_params`). It also
compares `chunk_size` in the inputs JSON against `CHUNK_SIZE` in
`src/storage.rs` and prints a warning to stderr on any drift.

Golden-output test: `make storage-rent-estimator` (runs in CI). Refresh after an intentional change with
`make storage-rent-estimator-golden`; see `docs/CONTRIBUTING.md` → *Storage rent estimator golden refresh*.
Invalid inputs exit 2 with the stable messages listed in `docs/STORAGE_RENT_ESTIMATOR.md`.

### TrustBridge Python client CLI failures

`TrustBridgeClient` waits up to 30 seconds for each Stellar CLI call by
default. Library callers can override this with the positive
`timeout_seconds` constructor argument. `StellarCLIError.reason_code` is one
of `cli_exit`, `invalid_json`, `timeout`, or `cli_unavailable`; the associated
`returncode` is the CLI exit status, `0` for invalid JSON, `124` for timeout,
or `127` when the CLI cannot be executed. Timeout errors also include the
`timeout_seconds` value. The export and payout scripts continue to print
`ERROR:` and exit non-zero on these failures.

CLI argument values and method arguments are redacted from exception text,
stderr details, and the stored diagnostic command. Actionable hints are
selected from the original CLI error text before redaction. These tests use a
temporary fake `stellar` executable on `PATH`; they make no network calls:

```bash
PYTHONDONTWRITEBYTECODE=1 python3 scripts/test_trustbridge_client.py
# Ran 4 tests ... OK

make test-trustbridge-client
```
