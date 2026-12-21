# TypeScript Differential Tests

The Node test runner decodes the checked-in `get_address` ScVal XDR with
`@stellar/stellar-sdk` and compares every field with the Rust-produced golden.
It tests both a registered record and a missing record. The canonical fixture
is [`tests/testdata/bindings/get_address_simulate.v1.json`](../tests/testdata/bindings/get_address_simulate.v1.json),
which `tests/bindings_golden.rs` checks byte for byte against contract output.

## Run locally

Requires Node.js 20+ and npm:

```bash
cd ts-differential-tests
npm ci
npm test
```

From the repository root, `make diff-test` runs the same tests. When the
contract's `get_address` return shape intentionally changes, regenerate the
shared golden with `UPDATE_GOLDEN=1 cargo test --test bindings_golden` and
review the resulting diff alongside the TypeScript decoder.

## CI entry point

The `diff-test` job in [`.github/workflows/ci.yml`](../.github/workflows/ci.yml)
runs `make diff-test` (`npm ci` + `npm test`, Node.js 20, npm cache keyed on
`package-lock.json`) on pull requests to `main` and pushes to `main`. The
`node --test` output names the failing test, so an XDR decoding or
golden-value mismatch shows which fixture diverged. Keep that job required in
the repository's branch protection rules to block merges until it passes.

The older `fixtures/get_address_octocat.*` files are placeholders and are not
used by the CI entry point. The shared Rust golden above is the source of
truth for these tests.

## Upgrade, RBAC, and multisig XDR fixture coverage (Issue #599)

Seven event fixtures under `fixtures/` are generated from deterministic
Rust contract-event payloads, including `upgraded_event`,
`role_granted_event`, `role_revoked_event`, and the four multisig upgrade
proposal lifecycle events. The event data XDR is base64 encoded in `.xdr`
files, with `fixture_version`, `event_kind`, `ledger_hint`, and sample
`timestamp` in the corresponding `.meta.json` sidecars. Fields annotated
`#[topic]` in `src/events.rs` are event topics, not data XDR fields.

To regenerate from the repository root:

```bash
make xdr-fixtures
make diff-test
```

The first command invokes the ignored Rust generator test and prints marked
fixture blocks. Copy the emitted XDR and JSON blocks into their matching files
under `ts-differential-tests/fixtures/`; `make xdr-fixtures` does **not**
write these files itself. The second command verifies the committed fixture
data against the TypeScript decoder. Regenerate and review all affected golden
pairs when a payload changes; bump `fixture_version` if the layout is
incompatible. No additional environment variables are required.


## Verification and bot-status XDR fixture coverage (Issue #1067)

Four additional event fixtures under `fixtures/` cover the verification and
bot-status lifecycle: `verified_event`, `verification_revoked_event`,
`verification_configured_event`, and `bot_status_changed_event`. They follow
the same `.xdr` + `.meta.json` envelope as the Issue #599 fixtures, and
`fixtures.test.js` asserts the decoded field types for each payload (including
that `#[topic]` fields such as `github_username` and `admin` are absent from
the data map). Regenerate them with `make xdr-fixtures` and verify with
`make diff-test`.

## Registration lifecycle XDR fixture coverage (Issue #1066)

Three additional event fixtures under `fixtures/` cover the registration
lifecycle: `registered_event`, `removed_event`, and `renamed_event`. They use
the same `.xdr` + `.meta.json` envelope as the Issue #599 fixtures, with
realistic non-default field values (a sponsor address on `registered_event`,
`verification_cleared: true` on `renamed_event`). `fixtures.test.js` asserts
the decoded field types for each payload, including that `#[topic]` fields
(`github_username`, `old_username`, `new_username`) are absent from the data
map. Regenerate them with `make xdr-fixtures` and verify with
`make diff-test`.

## Pull-request fixture pairing gate (Issue #988)

Changes to Rust-side differential fixtures must be accompanied by the matching
TypeScript decoder/test update, and TypeScript fixture changes must be paired
with the Rust golden update. CI runs \`make fixture-pairing\` against the actual
pull-request base ref (with full Git history available from checkout), so a PR
targeting a non-default branch is compared to that branch rather than assuming
\`main\`.

Run the gate locally with:

\`\`\`bash
make fixture-pairing BASE_REF=origin/main
make fixture-pairing-self-test
\`\`\`

The self-test creates a temporary Git repository and confirms that a
Rust-fixture-only change fails while a paired Rust/TypeScript change passes.

## Rotation, role grant, challenge, staged WASM, attestation, oracle and audit config XDR fixtures (Issues #1069–#1072)

Fourteen more event fixtures under `fixtures/` cover:

| Issue | Fixtures |
|-------|----------|
| #1069 | `rotation_requested_event`, `rotation_executed_event`, `rotation_cancelled_event` |
| #1070 | `role_grant_pending_event`, `role_grant_cancelled_event` |
| #1071 | `challenge_started_event`, `challenge_cancelled_event`, `challenge_completed_event` |
| #1072 | `wasm_staged_event`, `staged_wasm_cleared_event`, `upgrade_attested_event`, `attestation_cleared_event`, `oracle_allowlist_rotated_event`, `audit_config_changed_event` |

They use the same `.xdr` + `.meta.json` envelope as the Issue #599 fixtures,
plus one extra sidecar key: `fields`, an object holding the exact decoded
value of every data (non-`#[topic]`) field. Encoding of `fields` values:

| XDR type | JSON value |
|----------|------------|
| `Address` | strkey string (`G…` / `C…`) |
| `u32`, `u64` | number (u64 values must stay within `Number.MAX_SAFE_INTEGER`) |
| `bool` | boolean |
| `BytesN<32>` | lowercase hex string |
| `EventDomain` | object with `contract_id`, `contract_version` (`[major, minor, patch]`), `domain_version`, `network_id` (hex) |

`fixtures.test.js` (`exactEventSchemas`) pins the XDR type of every field,
asserts that `#[topic]` fields (`github_username`, `address`, `wasm_hash`,
`admin`) are absent from the data map, and compares every decoded value with
`meta.fields`. Failure-path tests mutate a fixture and confirm the checker
rejects a changed field type (u64 → u32), a missing field, a leaked topic
field, swapped address values and truncated XDR.

Regenerate with `make xdr-fixtures`, paste each block into its file, and
verify with `make diff-test`. No new environment variables or CI jobs.
