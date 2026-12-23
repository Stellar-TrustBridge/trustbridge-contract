# ABI Notes

This document tracks the stable ABI surface exposed by the TrustBridge contract,
including storage layout versions and field ordering that external consumers
(notably dashboard export consumers) depend on.

## Staged WASM entrypoints (Issue #594)

The **canonical exported Soroban function names** are defined by the
`#[contractimpl]` on `TrustBridgeContract` in [`src/lib.rs`](../src/lib.rs).
Use these exact names after `--` in `stellar contract invoke` and in
[`tests/auth_matrix.csv`](../tests/auth_matrix.csv):

| Exported function | Rust signature (excluding `env: Env`) | Authorization |
|---|---|---|
| `stage_wasm` | `stage_wasm(caller: Address, wasm_hash: BytesN<32>) -> Result<(), ContractError>` | Admin or `Role::Upgrader`; caller must sign |
| `get_staged` | `get_staged() -> Option<StagedWasm>` | Public read; no auth |
| `clear_staged` | `clear_staged(caller: Address) -> Result<(), ContractError>` | Admin only; caller must sign |

`StagedWasm` contains `wasm_hash: BytesN<32>`, `staged_by: Address`,
and `staged_at: u64`. A new `stage_wasm` replaces the slot; `clear_staged`
succeeds even when the slot is empty. While a hash is staged,
`execute_upgrade` rejects a different hash with `StagedWasmMismatch`.
See the [operator commands](ADMIN_RUNBOOK.md#staged-wasm-cli-recipes)
and [security rules](SECURITY.md#staged-wasm-slot-issue-300).

**Names that are not ABI entrypoints:** `get_staged_wasm`,
`set_staged_wasm`, and `clear_staged_wasm` are internal storage
helpers in [`src/staged_wasm.rs`](../src/staged_wasm.rs), not CLI
functions. `commit_staged_wasm` is **not exported** and has no
backward-compatibility alias; clients using that old name must migrate
to the documented staging/upgrade flow. Do not substitute
`clear_staged_wasm` for `clear_staged` in a contract invocation.

## export_page layout

The `export_page` storage encoding is versioned and pinned by a golden layout
file at `trustbridge-contract/abi/export_page.layout.golden`. The golden file is
the source of truth for the encoded field order and types; the contract's
`src/storage.rs` must encode `export_page` to match it exactly.

- **Layout version:** `1`
- **Fields (in encoding order):**
  1. `page_id`
  2. `owner`
  3. `entries`
  4. `updated_at`

### Drift enforcement

The test suite in `trustbridge-contract/tests/export_page_layout.rs` validates
the current `export_page` storage encoding against
`abi/export_page.layout.golden`. Any change to the encoding that is not reflected
in the golden file causes these tests to fail, so CI fails on layout drift.

When the layout intentionally changes, bump the layout version above, update
`abi/export_page.layout.golden`, and update the expectations in
`tests/export_page_layout.rs` in the same change.

## AuditConfig

`AuditConfig` controls on-chain audit behavior. Its fields, types, and default
values are part of the stable ABI surface and are documented here so external
consumers can reason about audit trails without reading the contract source.

- **Fields (in encoding order):**
  1. `enabled` (`bool`) — whether audit event recording is active. **Default:** `true`
  2. `max_events` (`u32`) — ring-buffer size: maximum number of audit events retained
     in instance storage before the oldest is evicted. **Default:** `1000`
  3. `log_unauthorized` (`bool`) — whether failed authorization attempts are recorded
     as `AuditEventType::UnauthorizedAttempt` (code 6). Set to `false` to suppress
     spam from probing bots; `AuditStats.unauthorized_attempts` still increments.
     **Default:** `true`

> **ABI note:** Earlier drafts of this document listed `retention_epochs`,
> `max_events_per_epoch`, and `require_actor`. Those fields **do not exist** in
> the implementation. The canonical field list above matches `src/audit.rs`
> exactly. Codes are append-only — do not renumber existing fields.

### Defaults

When no `AuditConfig` has been explicitly stored (i.e. `set_audit_config` has
never been called), the contract behaves as if the defaults above are in effect
via `AuditConfig::default()`. Defaults are chosen to keep audit trails on by
default and to bound storage growth; disabling auditing or lowering retention is
an explicit, authorized action.

### Entry points

| Function | Auth | Notes |
|---|---|---|
| `get_audit_config() -> AuditConfig` | None | Returns stored config or default |
| `set_audit_config(caller, enabled, max_events, log_unauthorized)` | Admin only | Persists config, emits `AuditConfigChangedEvent`, appends `AuditConfigChanged` log entry |

### Mutation authorization

`AuditConfig` may only be mutated by the contract admin. Unauthorized callers are
rejected with `NotAuthorized` (code 3) and the stored configuration remains
unchanged. The authorization check is enforced in `src/lib.rs` and covered by
tests asserting unauthorized mutation attempts are rejected and themselves logged
as `UnauthorizedAttempt` entries (using the pre-change config so an
attacker cannot suppress their own trace via a failed disable-then-probe).

### AuditEventType codes (append-only)

| Code | Name | Description |
|------|------|-------------|
| 1 | `ContractInitialized` | `initialize` called |
| 2 | `UserRegistered` | `register` / `register_sponsored` succeeded |
| 3 | `UserRemoved` | `remove` / `batch_remove` removed a record |
| 4 | `UserVerified` | `verify` / `batch_verify` verified a record |
| 5 | `AdminAction` | Generic admin operation |
| 6 | `UnauthorizedAttempt` | Auth check failed; gated on `log_unauthorized` |
| 7 | `DataExported` | Paginated export operation |
| 8 | `VerificationRevoked` | `revoke_verification` revoked a record |
| 9 | `UserRenamed` | `rename` moved a registration |
| 10 | `ContractPaused` | `pause` / `emergency_pause` / `set_paused` |
| 11 | `ContractUnpaused` | `unpause` / `clear_emergency_pause` |
| 12 | `RoleChanged` | `set_role` / `activate_role` granted a role |
| 13 | `ContractUpgraded` | `upgrade` replaced the WASM |
| 14 | `AuditConfigChanged` | `set_audit_config` mutated the config |

> Codes are **append-only**. Indexers store the numeric discriminant; renumbering
> silently re-labels historical entries. New variants must be added at the end.

`tests/testdata/abi/public_entrypoints.golden.json` is a sorted snapshot of
public function names and arity taken from `docs/abi.json`. `make abi-check`
and `tests/abi_entrypoints_golden.rs` fail when an entrypoint is removed,
renamed, or changes arity. Refresh with
`make abi-entrypoints-golden` only for an intentional public ABI change (Issue
#631). It regenerates `docs/abi.json` and this entrypoint snapshot. For manual
refreshes, the underlying command is
`python3 scripts/generate_abi_json.py --update-entrypoints-golden`. See
[the ABI testdata README](../tests/testdata/abi/README.md).

### Module-split exports (Issue #771)

After moving entrypoints between `src/` modules, refresh the public snapshot in
this order:

1. Confirm every public contract function is re-exported from `src/lib.rs`.
   Module-internal helpers — including anything `pub(crate)` or referenced as
   `module::helper` — are **not** ABI surfaces and must not appear in
   `docs/abi.json` or the golden.
2. Refresh the generated ABI and public-entrypoint golden with
   `make abi-entrypoints-golden`; use it after adding public health-probe or
   reverify entrypoints.
3. Run `cargo test --test abi_entrypoints_golden && make abi-check` and review
   the golden diff: only intended `(name, arity)` changes may appear.
4. Commit `docs/ABI.md`, `docs/abi.json`, the golden, and any `src/lib.rs`
   export change together. `tests/abi_entrypoints_golden.rs` fails on a
   missing, renamed, or arity-changed entrypoint and on an extra helper entry;
   error codes stay in `abi/contract_error_codes.golden`.

`tests/testdata/bindings/get_address_simulate.v1.json` is a versioned golden of
the `ScVal` XDR that `simulateTransaction` returns for `get_address` (hit and
miss). `tests/bindings_golden.rs` fails when the contract encoding drifts, and CI
uploads the file as the `bindings-golden-fixtures` artifact for
`trustbridge-action/src/soroban.ts` to consume. See
[the fixture README](../tests/testdata/bindings/README.md).

### CI Integration

The `differential-tests` CI job runs after the main quality gate and verifies
TypeScript decode matches Rust golden values. This catches ABI drift early in
the PR pipeline.

---

## Types

### ContributorRecord

```rust
struct ContributorRecord {
    stellar_address: Address,
    payout_address: Address,     // separate payout recipient from identity
    registered_at: u32,  // u32 saves 4 bytes vs u64; sufficient until ~2106
    verified: bool,
    is_bot: bool,
}
```

### Stats

```rust
struct Stats {
    total: u32,
    verified: u32,
    ever_verified: u32,
}
```

### ExportPage

Returned by `get_registered_paginated` and `get_public_paginated`. Unlike
`get_all_registered`, each entry is a full `ContributorRecord` — so `verified`
is available directly, with no second call needed (Issue #96).

```rust
struct ExportPage {
    records: Vec<(String, ContributorRecord)>,
    next_cursor: Option<u32>,
    total: u32,
    has_more: bool,
}
```

### Export page byte layout (v1)

Snapshot pinned by Issue #808. `ExportPage` is a Soroban XDR type. Offline attestors and dashboard parsers
must treat the following as a stable snapshot:

| Element | Encoding rule |
|---------|---------------|
| `String` / `Vec` | 4-byte unsigned big-endian length prefix, then items in declaration order |
| `u32` (`total`, `registered_at`, `next_cursor` when present) | 4 bytes, **big-endian** |
| `bool` (`has_more`, `verified`) | XDR boolean |
| `Option<u32>` (`next_cursor`) | XDR union: discriminant, then the `u32` only when present |
| `ContributorRecord` | `stellar_address`, `registered_at`, `verified` in that order — never reorder |
| `Address` | Soroban XDR `Address` encoding; do not assume a raw 32-byte public key |

`registered_at` was narrowed from `u64` to `u32`, so its maximum is
`4294967295` (~2106). A value above that is not a valid v1 record.

The off-chain JSON emitted by `scripts/export_registry.sh` snapshots the same
field order:

```json
{
  "schema_version": 1,
  "contract_id": "C...",
  "network": "testnet",
  "exported_at": "2026-01-01T00:00:00Z",
  "count": 2,
  "records": [
    {
      "github_username": "octocat",
      "stellar_address": "G...",
      "verified": true,
      "registered_at": 1732800000
    }
  ]
}
```

Verify a file against the snapshot with:

```bash
make check-export-layout FILE=registry-export-testnet.json
# or: ./scripts/check_export_layout.sh registry-export-testnet.json
```

The checker reports `LAYOUT_MISMATCH` with the expected field order and exits
non-zero for reordered/renamed fields, wrong types, malformed JSON, or a
`registered_at` outside the `u32` range. Any intentional change to this layout
must bump `schema_version`, update the checker, and update
[DEPLOYMENT.md § Registry Export & Import](DEPLOYMENT.md#registry-export--import).

### BatchSummary

Returned by `batch_verify` and `batch_remove`. `success_rate` is an integer
percentage clamped to `0..=100`: `0` when `total == 0`, `100` when
`successful >= total`, otherwise rounded half-up
(`calculate_verification_percentage` semantics in
[CONTRACT_HEALTH.md](CONTRACT_HEALTH.md#verification-percentage-semantics-issue-978)).

Helper semantics (Rust `BatchSummary` methods, not ABI fields) are pinned by
`src/batch.rs` tests and consumed by operator tooling:

- `all_successful()` — `true` only when `total > 0` and `failed == 0`. An empty
  batch (`total == 0`) is **not** all-successful: no work ran, so scripts must
  not treat an empty result as success.
- `any_successful()` — `true` when `successful > 0`; `false` for empty and
  all-failed batches.

Contract batch entry points reject an empty `usernames` list with
`InvalidBatchSize` (code 14) before returning a summary, so an empty batch is
not a contract result; the helper semantics still guard callers that construct
summaries directly.

```rust
struct BatchSummary {
    total: u32,
    successful: u32,
    failed: u32,
    success_rate: u32,
}
```

### Role (u32 discriminant)

```rust
enum Role {
    Admin = 1,
    Upgrader = 2,
    /// May call `verify` only.
    Verifier = 3,
    /// May call `revoke_verification` only (Issue #212 — Verifier/Revoker split).
    Revoker = 4,
}
```

**Role matrix (Issue #212):**

| Role | `verify` | `revoke_verification` | `upgrade` | `set_role` |
|------|----------|-----------------------|-----------|------------|
| Admin | ✅ | ✅ | ✅ | ✅ |
| Verifier | ✅ | ❌ | ❌ | ❌ |
| Revoker | ❌ | ✅ | ❌ | ❌ |
| Upgrader | ❌ | ❌ | ✅ | ❌ |

**Optional expiry (Issues #221, #428):** `set_role` grants a role with no
expiry. `set_role_with_expiry(target, role, expires_at: Option<u64>)` grants
the same role with an optional Unix timestamp. The grant is active only while
`ledger.timestamp() < expires_at`; at the exact expiry timestamp it is
expired. Every privileged role-gated entrypoint checks expiry before role
authorization, including `verify`, `batch_verify`, `revoke_verification`, all
Upgrader actions, and `execute_batch_remove`'s second-signer check. An expired
grant is rejected with `RoleExpired` (error code 57), not the generic
`NotAuthorized` error. Renew the role with `set_role` or
`set_role_with_expiry` before retrying. Expiry is **lazy**: stored role and
expiry entries remain until `remove_role` deletes them. Read APIs such as
`get_role`, `has_role`, and `get_role_holders` report an expired grant as
absent; `get_role_expiry(address)` continues to return its raw timestamp.
The contract admin's identity (`ADMIN_KEY`, checked by `has_admin_role`) is a
separate immutable authority and is not affected by expiry on its RBAC
`Role::Admin` grant.

### HealthSnapshot

Returned by `get_health` (Issue #210).

```rust
struct HealthSnapshot {
    paused: bool,
    version: Vec<u32>,          // [major, minor, patch]
    total: u32,
    verified: u32,
    cooldown_secs: u64,
    cooldown_remaining_secs: u64,
    attestation_present: bool,
}
```

### HealthProbes

Returned by `get_health_probes` (Issue #668). Never errors — an
uninitialized deployment reports `admin_set: false`.

```rust
struct HealthProbes {
    paused: bool,
    admin_set: bool,
    index_gen: u32,             // bumped on every index removal
}
```

### ChallengeRecord

Returned by `get_challenge` (Issue #214).

```rust
struct ChallengeRecord {
    challenged_by: Address,
    started_at: u64,
    resolve_after: u64,
}
```

### PauseReason (u32 discriminant, Issue #1)

Typed reason codes for `pause`, `unpause`, and `set_paused` (Issue #211). Stored
on-chain alongside the pause flag so Wave incident responders can distinguish
maintenance from a security freeze without replaying event history.

All mutation entry points that flip the pause flag require a valid `PauseReason`;
unknown codes fail with [`ContractError::InvalidPauseReason`] (code 21).

**Exhaustiveness guarantee**: The discriminant table below is the complete set.
Adding a new variant breaks `tests/pause_reason_exhaustiveness.rs` until this
table, `src/storage.rs::PauseReason`, and the test's `DOCUMENTED_VARIANTS` are
all updated together — so undocumented pause reasons cannot ship.

| Code | Name | When to use |
|------|------|-------------|
| 1 | `Maintenance` | Planned upgrade window or routine admin maintenance |
| 2 | `SecurityIncident` | Freeze after a detected exploit or suspicious activity |
| 3 | `RegulatoryHold` | Compliance or legal hold requirement |
| 4 | `Unpause` | Resuming normal operation (used with `unpause`) |
| 99 | `Other` | Any reason not covered above |

Codes are **append-only**: indexers store the numeric discriminant, so renumbering
silently re-labels historical entries. New variants must be added with an unused
code at the end. `PauseReason::is_valid(code)` returns `true` for every code in
this table and `false` otherwise; `PauseReason::from_code(code)` maps back to the
variant or `None` for unrecognized codes.

**Wave operator usage**: An unprimed Wave testnet with incident responders unfamiliar
with these codes may misclassify a `SecurityIncident` pause as routine maintenance
or vice versa. Document the discriminant-to-meaning table in `docs/TESTNET_CHECKLIST.md`
and `docs/ADMIN_RUNBOOK.md` so responders have it on hand during an incident (see
Issue #4).

### RevokeReason (u32 discriminant)

| Code | Name |
|------|------|
| 1 | `IdentityFraud` |
| 2 | `CompromisedKey` |
| 3 | `Regulatory` |
| 4 | `DuplicateRegistration` |
| 5 | `OperatorError` |
| 6 | `GdprErasure` |
| 99 | `Other` |

### ContractError (u32 discriminant)

| Code | Name | Description |
|------|------|-------------|
| 1 | `AlreadyInitialized` | Contract already has an admin |
| 2 | `NotInitialized` | Contract not yet initialized |
| 3 | `NotAuthorized` | Caller lacks permission |
| 4 | `NotRegistered` | Username not in registry |
| 5 | `AlreadyVerified` | Username already verified |
| 6 | `NotVerified` | Cannot revoke verification because the username is not verified |
| 7 | `Paused` | Contract is paused for maintenance or emergency |
| 8 | `CooldownActive` | Upgrade cooldown period has not elapsed |
| 9 | `InvalidVersion` | Target version is not higher than current version |
| 10 | `InvalidRole` | Invalid or unauthorized role assignment |
| 11 | `InvalidUsername` | Username is empty, over `max_username_len`, or contains disallowed characters |
| 12 | `AttestationExpired` | Upgrade attestation's `expires_at` has passed |
| 13 | `UnattestedWasm` | `upgrade` hash does not match the live attestation |
| 14 | `InvalidBatchSize` | Batch call supplied zero items or more than the configured max, or `get_pending_reverify` called with `limit > MAX_PAGE_LIMIT` (100) |
| 15 | `InvalidReasonCode` | `revoke_verification` reason_code is not a known `RevokeReason` value |
| 16 | `ZeroAddress` | Supplied Stellar address is the well-known zero/burn address |
| 17 | `ChallengeAlreadyActive` | `start_challenge` called while a challenge is already open |
| 18 | `NoChallengeActive` | `cancel_challenge` or `complete_challenge` called with no active challenge |
| 19 | `ChallengeNotResolvable` | `complete_challenge` called before the delay has elapsed |
| 20 | `ChallengeActive` | `register` attempted while a challenge is active on the username |
| 21 | `InvalidPauseReason` | `pause` / `unpause` / `set_paused` given an unrecognized reason code |
| 22 | `AlreadyReserved` | `add_reserved` for a username already on the reserved list |
| 23 | `NotReserved` | Legacy reserved-name error code; `remove_reserved` is now idempotent and returns `Ok` |
| 24 | `UsernameReserved` | `register` for a username on the reserved list |
| 25 | `ReservedListFull` | Reserved list has reached its maximum size |
| 26 | `AdminTransferPending` | `propose_admin_transfer` while a transfer is already pending |
| 27 | `AdminTransferDelayActive` | `execute_admin_transfer` before the delay has elapsed |
| 28 | `NoPendingAdminTransfer` | `execute_admin_transfer` with no pending proposal |
| 29 | `AttestationRequired` | `upgrade` without an attestation while attestation-required mode is on |
| 30 | `NetworkMismatch` | Instance state was initialized on a different network than the one executing (Issue #231 / #401) |
| 31 | `VerifierAllowlistFull` | `add_verifier` would exceed the `MAX_VERIFIERS` cap (Issue #293) |
| 32 | `VerifierNotAllowlisted` | `remove_verifier` for an address not on the allowlist (Issue #293) |
| 33 | `VerifierExpiryInPast` | `add_verifier` given a non-zero `expires_at` not in the future (Issue #293) |
| 34 | `NoPendingRoleGrant` | `activate_role` / `cancel_role_grant` with no pending grant (Issue #220) |
| 35 | `RoleGrantNotReady` | `activate_role` before the grant's timelock elapsed (Issue #220) |
| 36 | `ProvenanceMissing` | `assert_build` / `set_provenance_digests` before any provenance record exists (Issue #225) |
| 37 | `ProvenanceMismatch` | `assert_build` given a hash that does not match stored provenance (Issue #225) |
| 39 | `StagedWasmMismatch` | `upgrade` / `execute_upgrade` was given a WASM hash that does not match the staged-WASM slot (Issue #300) |
| 40 | `UpgradeProposalAlreadyPending` | `propose_multisig_upgrade` was called while a proposal is already live (Issue #301) |
| 41 | `NoUpgradeProposalPending` | `approve_upgrade` / `execute_upgrade` / `cancel_upgrade_proposal` was called with no live proposal (or a proposal id that does not match) (Issue #301) |
| 42 | `UpgradeProposalAlreadyApproved` | `approve_upgrade` was called by an address that already approved this proposal (Issue #301) |
| 43 | `UpgradeProposalDelayActive` | `execute_upgrade` was called before the proposal's delay elapsed (Issue #301) |
| 44 | `UpgradeProposalInsufficientApprovals` | `execute_upgrade` was called before the approval threshold was met (Issue #301) |
| 45 | `ThresholdExceedsSignerCap` | `set_upgrade_threshold` was called with a value greater than `MAX_UPGRADE_SIGNERS`, making the threshold unreachable (Issue #795) |
| 46 | `FallbackListFull` | `register` was given more fallback addresses than `MAX_FALLBACK_ADDRESSES` |
| 47 | `UsernameTaken` | `rename` was called with a `new_username` that is already registered |
| 48 | `RotationRequired` | `register` was asked to change the registered address while the rotation delay is armed (Issue #234) — use the request/execute rotation flow |
| 49 | `RotationPending` | A rotation is already pending for this username (Issue #234) |
| 50 | `NoRotationPending` | `execute_address_rotation` / `cancel_address_rotation` was called with no pending rotation (Issue #234) |
| 51 | `RotationNotReady` | `execute_address_rotation` was called before the delay has elapsed (Issue #234) |
| 52 | `InvalidCursor` | A pagination cursor no longer decodes against the current registry state (Issue #215) |
| 53 | `VerifyRateLimited` | A non-admin caller would exceed its per-ledger verify/revoke cap (Issue #292) |
| 54 | `DualControlRequired` | `batch_remove` was called with a batch larger than the configured dual-control threshold (Issue #219) — use `propose_batch_remove` / `execute_batch_remove` instead |
| 55 | `BatchRemoveProposalPending` | `propose_batch_remove` was called while a proposal is already pending (Issue #219) |
| 56 | `NoPendingBatchRemove` | `execute_batch_remove` / `cancel_batch_remove` was called with no live (or already-expired) proposal (Issue #219) |
| 57 | `RoleExpired` | A role-gated privileged invocation was made at or after the role's expiry timestamp |
| 58 | `OracleProofBadLayout` | `verify_with_proof`: empty `message` or all-zero `signature` (structurally malformed proof) |
| 59 | `OracleProofNotAllowlisted` | `verify_with_proof`: `oracle_pubkey` is not on the oracle allowlist (always, when it is empty) |
| 60 | `OracleProofExpired` | `verify_with_proof`: ledger timestamp exceeds non-zero `expires_at` by more than 30 seconds |
| 61 | `OracleProofBadSignature` | `verify_with_proof`: signature is not a canonical Ed25519 encoding |
| 62 | `AddressMismatch` | `verify_with_oracle_proof`: proof message is not bound to the record's current `stellar_address` |

> **`NetworkMismatch` moved from 21 to 30.** This table previously listed it at
> code 21 while the enum had `InvalidPauseReason` there and no `NetworkMismatch`
> variant at all — a client built from these docs would have decoded a bad
> pause-reason as a network mismatch (Issue #402). Code 30 was an unused gap, so
> filling it leaves every other discriminant untouched and is not an ABI break.
> `scripts/check_error_codes.sh` now fails CI if this table, `src/error.rs`, and
> `abi/contract_error_codes.golden` drift apart again.
>
> The checker itself is covered by `scripts/test_check_error_codes.sh`
> (`make error-codes-test`, Issue #1086), which runs it against temporary copies
> with a renumbered variant, a variant missing from the golden, a missing row in
> this table, a duplicate code, an unparseable enum, and a clean tree, asserting
> the exit code (`0` clean, `1` drift) and the `error-codes:` messages.

`ContractError::from_code(u32)` maps every code in this table back to the typed
variant and returns `None` for any unrecognized code. Every code round-trips
through `from_code(variant.code()) == Some(variant)` — verified by the unit
tests in `src/lib.rs` (`test_error_from_code_is_inverse_of_code`).

#### Off-chain error categories

`ContractError::category()` (`src/error.rs`) maps every variant to one of three
buckets so dashboards and transaction runners can choose a response without
parsing display strings or maintaining an independent code list. The match is
exhaustive at compile time — a new variant cannot be added without classifying
it. `ContractError::is_retryable()` is the shorthand for
`category() == Retry`.

| Category | Meaning | Off-chain action |
|----------|---------|------------------|
| `Retry` | Transient condition may clear after time or another state change | Retry the same request with bounded backoff; avoid duplicate side effects |
| `Auth` | Caller or configured allowlist/role prerequisite is not satisfied | Do not retry with the same credentials; have an authorized key holder resolve it |
| `Fatal` | This exact request is not classified as automatically retryable | Stop automatic retries; correct the request or require operator/caller intervention |

Use the category for dashboard grouping and automation, and show the numeric
code plus the matching `Display` text to the operator. Do not infer a bucket
from the human-readable string. `Paused` and `AttestationRequired`, for example,
are `Fatal` in the current implementation even though an operator may later
change the contract state; dashboards must follow the enum mapping rather than
guessing that every wait condition is retryable.

<!-- error-category-mapping:start -->
| Category | Variants (exact `ContractError::category()` mapping) |
|----------|-------------------------------------------------------|
| `Auth` | `NotAuthorized`, `InvalidRole`, `VerifierNotAllowlisted`, `VerifierExpiryInPast`, `RoleExpired`, `OracleProofNotAllowlisted` |
| `Retry` | `CooldownActive`, `ChallengeNotResolvable`, `AdminTransferDelayActive`, `RotationNotReady`, `VerifyRateLimited`, `UpgradeProposalDelayActive`, `UpgradeProposalInsufficientApprovals`, `RoleGrantNotReady` |
| `Fatal` | `AlreadyInitialized`, `NotInitialized`, `NotRegistered`, `AlreadyVerified`, `NotVerified`, `Paused`, `InvalidVersion`, `InvalidUsername`, `AttestationExpired`, `UnattestedWasm`, `InvalidBatchSize`, `InvalidReasonCode`, `ZeroAddress`, `ChallengeAlreadyActive`, `NoChallengeActive`, `ChallengeActive`, `InvalidPauseReason`, `AlreadyReserved`, `NotReserved`, `UsernameReserved`, `ReservedListFull`, `AdminTransferPending`, `NoPendingAdminTransfer`, `AttestationRequired`, `NetworkMismatch`, `VerifierAllowlistFull`, `NoPendingRoleGrant`, `ProvenanceMissing`, `ProvenanceMismatch`, `StagedWasmMismatch`, `UpgradeProposalAlreadyPending`, `NoUpgradeProposalPending`, `UpgradeProposalAlreadyApproved`, `ThresholdExceedsSignerCap`, `FallbackListFull`, `UsernameTaken`, `RotationRequired`, `RotationPending`, `NoRotationPending`, `InvalidCursor`, `DualControlRequired`, `BatchRemoveProposalPending`, `NoPendingBatchRemove`, `OracleProofBadLayout`, `OracleProofExpired`, `OracleProofBadSignature`, `AddressMismatch` |
<!-- error-category-mapping:end -->

Completeness is enforced by `src/error.rs` unit tests
(`every_error_code_has_a_category`, `retryable_errors_are_the_transient_set`,
`auth_failures_are_classified_as_auth`, `bad_request_errors_are_fatal`).

---

### RoleHolder (Issue #228)

| Field | Type | Notes |
|-------|------|-------|
| `address` | `Address` | Address holding the role |
| `role` | `Role` | Role held, as the `Role` discriminant |

### PendingRotation (Issue #234)

Returned by `get_pending_rotation`. Represents an address rotation that has
been requested but not yet executed.

| Field | Type | Notes |
|-------|------|-------|
| `new_address` | `Address` | The address the registration will move to on execution |
| `requested_at` | `u64` | Ledger timestamp the rotation was requested |
| `executable_at` | `u64` | Earliest ledger timestamp at which `execute_address_rotation` may succeed |

### PendingBatchRemove (Issue #219)

Returned by `get_pending_batch_remove`. Represents a dual-control batch-remove
proposal that has been queued but not yet executed or cancelled.

| Field | Type | Notes |
|-------|------|-------|
| `usernames` | `Vec<String>` | Exact usernames to remove on execution |
| `proposed_by` | `Address` | Address that called `propose_batch_remove`; `execute_batch_remove` rejects this address as executor |
| `proposed_at` | `u64` | Ledger timestamp the proposal was created |

### ExportAttestation (Issue #223)

Returned by `export_attestation`. Bundles a paginated export page with a
deterministic SHA-256 digest so off-chain consumers can verify the export
matches what the contract held at the snapshot ledger.

| Field | Type | Notes |
|-------|------|-------|
| `page` | `ExportPage` | The page as `get_registered_paginated` would return it |
| `digest` | `BytesN<32>` | SHA-256 over `page`'s XDR encoding |
| `version` | `Vec<u32>` | Contract version `[major, minor, patch]` at snapshot time |
| `ledger` | `u32` | Ledger sequence the snapshot was taken at |

**Digest stability (Issue #778).** The `digest` field is computed as
`sha256(page.to_xdr(env))` (`storage::build_export_digest`) over exactly
the `records`, `next_cursor`, `total`, `merkle_root`, and `has_more` fields
of `ExportPage` — never over `version`, `ledger`, or any wall-clock value.
This means:

- The same registry content, queried with the same `cursor`/`limit`, always
  produces the same digest, regardless of when the query runs, which
  contract instance holds the data, or which ledger sequence the query
  happens to run at.
- A verifier reproducing the digest offline for an air-gapped audit only
  needs the `page` bytes, not the `version` or `ledger` fields — those two
  are attestation metadata about *when* the snapshot was taken, not inputs
  to the hash.
- Any change to `ExportPage`'s field set or field order is an XDR/ABI
  break that changes every subsequent digest; such a change must go
  through `tests/export_page_layout.rs`'s golden-file check
  (`abi/export_page.layout.golden`) and be called out in this document.

Locked by `tests/export_attestation_digest_stability.rs`, which asserts
digest stability across repeated calls, across independent contract
instances holding identical content, across paginated sub-queries, and
digest sensitivity to real content changes.

Pending re-verification flags (`PENDING_REVERIFY_KEY`, Issue #864) are
off-page advisory flags, not `ExportPage` XDR fields. They never block
`export_attestation` and never enter the digest directly; only the normal
record-field changes that set/clear a flag can change page bytes. Proven by
`tests/export_page_layout.rs::pending_reverify_attestation`.

### RecordProof (Issue #230)

Returned by `get_record_proof`. Lets a light client confirm a single
registration's existence and verified status without paging the full registry.

| Field | Type | Notes |
|-------|------|-------|
| `exists` | `bool` | `true` when a record is currently stored for the queried username |
| `verified` | `bool` | `true` when the record is verified; always `false` when `exists` is `false` |
| `registered_at` | `u32` | Ledger timestamp the record was last written; `0` when absent |
| `as_of_ledger` | `u32` | Ledger sequence at which the proof was taken |
| `ttl_threshold_ledgers` | `u32` | Remaining-TTL threshold below which the entry is bumped |
| `ttl_bump_ledgers` | `u32` | How far ahead of the current ledger a bump extends the entry |
| `key_prefix` | `Symbol` | Symbol half of the record's storage key |

### RepairReport (Issue #368)

Returned by `repair_index`. Contains the stored counter values and the values
recomputed by walking the index, so an operator can review any discrepancy
before committing a correction.

| Field | Type | Notes |
|-------|------|-------|
| `stored_count` | `u32` | Value of `count` read from instance storage |
| `recomputed_count` | `u32` | Value recomputed by walking the index |
| `stored_verified` | `u32` | Value of `verified` read from instance storage |
| `recomputed_verified` | `u32` | Value recomputed by counting `verified = true` records |
| `drifted` | `bool` | `true` when either counter differed from its recomputed value |

### VerifierAllowEntry (Issue #293)

| Field | Type | Notes |
|-------|------|-------|
| `address` | `Address` | Allowlisted verifier |
| `expires_at` | `u64` | Ledger timestamp after which the entry is inactive; `0` = no expiry |
| `added_at` | `u64` | Ledger timestamp the entry was added or last refreshed |

### EventDomain (Issue #226)

Attached as the `domain` field of **every** event this contract emits.

| Field | Type | Notes |
|-------|------|-------|
| `contract_id` | `Address` | Emitting contract instance |
| `network_id` | `BytesN<32>` | SHA-256 of the network passphrase |
| `contract_version` | `(u32, u32, u32)` | Contract version at emit time |
| `domain_version` | `u32` | Envelope schema version — currently `1` |

Indexers should scope deduplication to `(contract_id, network_id)`. See
[EVENT_INDEXING.md](./EVENT_INDEXING.md#event-domain-separation-issue-226).

This is an additive change to all 12 events: no field was renamed, retyped, or
removed, and topic assignments are unchanged. Consumers that decode events
positionally must be updated; consumers that ignore unknown fields need no
change.

## Batch size limits (Issue #227)

`batch_verify` and `batch_remove` are capped at **`MAX_WRITE_BATCH` = 25**
entries, not the generic `BatchConfig::default().max_batch_size` of 100.

The 100 was a shape check that was never derived from what a batch costs. Each
accepted entry pays a persistent read, a persistent write, a TTL extension, an
event publish, and an audit-log append; the worst case is a full batch of
39-character usernames that all need writing. Soroban exposes no host function
for querying remaining instruction budget, so a contract cannot check its
headroom mid-loop — a batch that overruns simply traps, with no partial success
to fall back on. The cap therefore has to be conservative and measured rather
than checked at runtime.

Passing more than 25 entries returns `InvalidBatchSize` (code 14) **before any
state is written**.

### Fail-before-write

`batch_verify` runs in two phases. Phase 1 resolves every entry and collects
only those that will actually change, writing nothing; phase 2 applies them.
A rejected batch therefore touches no state at all.

Both entry points now write each counter **once per batch** instead of a
read-modify-write per entry — 2 storage operations rather than 2N, and `count`
and `vcount` move exactly once, with no intermediate state in which one has been
advanced for some entries but not others.

Duplicate usernames within a single batch are collapsed in phase 1, so a
repeated entry is counted once against `vcount`.

**Raising `MAX_WRITE_BATCH` requires re-running `test_bench_batch_verify_max`
and `test_bench_batch_remove_max`, not just editing the constant.**

## Functions

### `stage_wasm(caller: Address, wasm_hash: BytesN<32>) -> Result<(), ContractError>`

Stages the intended upgrade hash; admin or Upgrader authorization required.
Replaces any existing staged slot.

### `get_staged() -> Option<StagedWasm>`

Public read of the staged slot, returning `None` when empty.

### `clear_staged(caller: Address) -> Result<(), ContractError>`

Admin-only, idempotent slot clearing. This is the exported function, not
the internal `clear_staged_wasm` helper; `commit_staged_wasm` is not exported.
A non-admin caller (including a `Role::Upgrader`) receives `NotAuthorized`;
when `AuditConfig.log_unauthorized` is true the rejection appends an
`UnauthorizedAttempt` audit entry with `details = "clear_staged"` and the
rejecting actor, while the staged slot remains untouched (Issue #812).

### `initialize(admin: Address) -> Result<(), ContractError>`

One-time setup. Stores the admin address and zeroes counters.

| | |
|---|---|
| **Auth** | None (protect at deployment time) |
| **Mutates** | Yes |
| **Errors** | `AlreadyInitialized` |

**Admin immutability (Issue #97) and rotation (Issue #195).** The admin address
set here cannot be overwritten by `initialize` again (a second call always fails
with `AlreadyInitialized`). Admin rotation is now supported via the two-step
`propose_admin_transfer` → `execute_admin_transfer` flow — see
[SECURITY.md § Admin Key Management](SECURITY.md#admin-key-management).

```bash
stellar contract invoke --id $ID --source deployer --network testnet --send=yes \
  -- initialize --admin G...
```

---

### `register(github_username: String, stellar_address: Address, fallback_addresses: Vec<Address>) -> Result<(), ContractError>`

Register or update a GitHub username mapping. `entity_type` distinguishes personal users (0), orgs (1), and teams (2). Teams require `org_name`.

| | |
|---|---|
| **Auth** | `stellar_address` must sign; if the username is already registered to a *different* address, that address must sign too; each fallback address must also sign |
| **Mutates** | Yes |
| **Errors** | `NotInitialized`, `Paused`, `InvalidUsername`, `ZeroAddress`, `FallbackListFull` |
| **Events** | `RegisteredEvent` |

**Zero-address rejection:**

`stellar_address` must not be the well-known zero/burn address
(`GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF`, the strkey
encoding of an all-zero ed25519 public key), or the call fails with
`ZeroAddress` (code 16), checked before `require_auth`. On a live network
`require_auth` would already reject this address — no private key exists for
it — but `mock_all_auths` in tests and local sandboxes bypasses that check, so
the explicit guard is what actually stops a mistaken zero-address registration
in those environments, and gives dashboard/indexer consumers a typed error
instead of an opaque auth failure. Use `is_address_zero` to pre-check.

**Username validation:**

`github_username` must be a well-formed GitHub handle or the call fails with
`InvalidUsername` (code 11) before any authentication or storage write:

| Rule | Accepted | Rejected |
|---|---|---|
| Length 1–39 characters | `a`, `octocat` | `""`, 40+ characters |
| ASCII only — no Unicode | `user123`, `bob-smith` | `café`, `аlice` (Cyrillic a), `user😀`, `中user` |
| ASCII alphanumerics, `-`, `_` | `user_123`, `bob-smith` | `a@invalid`, `dot.name`, `has space` |
| First and last character alphanumeric | `alice`, `7` | `-invalid`, `invalid-`, `_leading`, `trailing_` |
| No consecutive hyphens | `foo-bar-baz` | `foo--bar` |

**Case folding (Issue #194).** GitHub logins are case-insensitive, so every
persistent storage key built from `github_username` uses its ASCII-lowercased
canonical form — `Alice`, `ALICE`, and `alice` all resolve to one record.
Registering a case variant of an existing login updates that record (subject
to the same `old.stellar_address.require_auth()` protection a same-case
re-registration requires) rather than creating a second, independent entry.
Paginated exports and `get_all_registered` report the canonical (lowercased)
username; domain events report the raw string as submitted. See
[SECURITY.md § Username Case-Folding](SECURITY.md#5-username-case-folding-issue-194).

Two deliberate choices:

- **Underscores are accepted** even though GitHub itself rejects them. Records
  written before validation existed must stay removable, and `remove` looks a
  username up by exact key — a name that cannot be expressed could never be
  cleaned up.
- **Validation applies to `register` only.** Lookups, `remove`, `verify` and
  `revoke_verification` accept any username, for the same reason.

Checks run *before* `require_auth`, so a malformed username is rejected at the
cheapest point and the caller is not charged for an auth check on an invocation
that can never succeed. It is also what stops an unbounded key from reaching
persistent storage.

Behavior:

- New username → increment `count`, append to `idx`
- Existing username → update record; reset `verified` if address changed
- Existing username pointed at a new address → the **currently registered
  address must also authorize the call**. Without its signature the invocation
  fails at auth, so a username cannot be taken over by whoever calls `register`
  next.
- Cold-start registration from an initialized empty registry must expose the
  new record through both `get_address` and admin `get_all_registered`; this is
  covered by the Wave #50 regression test.
- If a verified username is updated to a new Stellar address, verification is
  cleared until the admin verifies the updated address. The Wave #49 regression
  test covers re-verification against the new address.
- Index-length invariant: every successful `register` increments `COUNT_KEY`
  **and** appends to `INDEX_KEY` atomically. A re-registration of an existing
  username does neither. See [SECURITY.md](SECURITY.md#index-length-invariant).

**Copy-pasteable examples**

```bash
# Register personal account
stellar contract invoke --id $ID --source deployer --network testnet --send=yes \
  -- register --github-username octocat --stellar-address G... --entity-type 0

# Register org
stellar contract invoke --id $ID --source deployer --network testnet --send=yes \
  -- register --github-username my-org --stellar-address G... --entity-type 1 --org-name my-org

# Register team
stellar contract invoke --id $ID --source deployer --network testnet --send=yes \
  -- register --github-username my-team --stellar-address G... --entity-type 2 --org-name my-org
# New registration (registrant signs with the Stellar address being registered)
stellar contract invoke --id $CONTRACT_ID \
  --source-account deployer \
  --network testnet \
  --send=yes \
  -- register \
  --github-username octocat \
  --stellar-address G...
```

```bash
# Re-point an existing username to a new address
# BOTH the old and new addresses must sign this call
stellar contract invoke --id $CONTRACT_ID \
  --source-account deployer \
  --network testnet \
  --send=yes \
  -- register \
  --github-username octocat \
  --stellar-address G...
```

**Common failure modes**

| Failure | Cause | Fix |
|---|---|---|
| `NotInitialized` (code 2) | Contract not yet initialized | Run `make invoke-init` first |
| `Paused` (code 7) | Contract is paused | Wait for unpause or contact admin |
| `InvalidUsername` (code 11) | Username empty, >39 chars, or contains disallowed characters | Use 1–39 ASCII alphanumerics, hyphens, underscores |
| `NotAuthorized` (code 3) | `stellar_address` did not sign, or old address did not sign on transfer | Ensure the correct source account is used |


---

### `register_sponsored(github_username: String, stellar_address: Address, sponsor: Address) -> Result<(), ContractError>`

Register or update a GitHub username mapping sponsored by a maintainer/account.

| | |
|---|---|
| **Auth** | Both `stellar_address` and `sponsor` must sign; if already registered to a different address, that old address must sign too (double-auth protection) |
| **Mutates** | Yes |
| **Errors** | `NotInitialized`, `Paused`, `InvalidUsername` |
| **Events** | `RegisteredEvent` (carrying the sponsor) |

```bash
stellar contract invoke --id $ID --source sponsor_key --network testnet --send=yes \
  -- register_sponsored --github-username octocat --stellar-address G... --sponsor G...
```

---

### `max_username_len() -> u32`

Returns the maximum accepted username length (currently `39`). Clients should
read this instead of hardcoding the limit, so relaxing the guard does not
require a client release.

| | |
|---|---|
| **Auth** | None |
| **Mutates** | No |

---

### `is_username_valid(github_username: String) -> bool`

Reports whether a username would pass the `register` guard, so a dashboard can
validate input before asking the user to sign.

| | |
|---|---|
| **Auth** | None |
| **Mutates** | No |

---

### `is_address_zero(address: Address) -> bool`

Reports whether `address` is the well-known zero/burn address that `register`
rejects, so a dashboard or indexer consumer can validate a Stellar address
before asking a user to sign — mirroring `is_username_valid`.

| | |
|---|---|
| **Auth** | None |
| **Mutates** | No |

---

### `usernames_match(a: String, b: String) -> bool`

Case-insensitive username equality, matching GitHub's own semantics. Off-chain
verification workflows use this to match a registration against a GitHub
identity without depending on the stored casing.

| | |
|---|---|
| **Auth** | None |
| **Mutates** | No |

Cost is linear in the number of comparisons and allocation-free — the
comparison runs on a fixed stack buffer. `make bench-username` records the
metered CPU/memory cost across 10–200 comparisons.

---

### `get_address(github_username: String) -> Option<ContributorRecord>`

Read-only lookup. Returns `null`/`None` if not registered.

| | |
|---|---|
| **Auth** | None |
| **Mutates** | No |

```bash
stellar contract invoke --id $ID --source deployer --network testnet \
  -- get_address --github-username octocat
```

> **Payout-address resolution (GitHub Action):** do **not** use `get_address`
> for CI payouts — it returns the record whether or not `verified` is set, so an
> unverified squatter registration would be paid. Use
> `get_address_if_verified` instead.

---

### `get_address_if_verified(github_username: String) -> Result<ContributorRecord, ContractError>`

Verified-only address lookup for CI payouts (Issue #287). `get_address` is left
unchanged; this is a versioned sibling read with stricter semantics.

| | |
|---|---|
| **Auth** | None |
| **Mutates** | No |
| **Works while paused** | Yes (same as `get_address`) |
| **Errors** | `NotRegistered` (code 4), `NotVerified` (code 6) |

| Registry state | Result |
|---|---|
| Registered **and** `verified == true` **and** not expired | `Ok(ContributorRecord)` |
| Registered but `verified == false` | `Err(NotVerified)` — code `6` |
| Verified, but the `config_verification` window has lapsed (`now >= verified_at + expires_in`) | `Err(NotVerified)` — code `6` |
| Never registered / removed | `Err(NotRegistered)` — code `4` |

Expiry uses the same lazy rule as `is_verification_active` (Issues #218,
#1080): with no verification config, or `expires_in == 0`, a verified record
never expires. The raw `verified` flag returned by `get_address` is not
cleared when the window lapses, so payout resolvers must use this read (or
`is_verification_active`), never `get_address(..).verified`.

```bash
stellar contract invoke --id $ID --source deployer --network testnet \
  -- get_address_if_verified --github-username octocat
```

**Action-oriented ABI note.** The payout resolver in the GitHub Action must:

1. Call `get_address_if_verified(github_username)`.
2. On `Ok`, read `payout_address` (falls back to `stellar_address`) and pay.
3. On **any** `Err` — both code `4` (`NotRegistered`) and code `6`
   (`NotVerified`) — **do not pay**. Surface the distinction in logs only; the
   pay/skip decision is the same for both.
4. Pause is *not* checked by this read. If payouts should also halt while the
   registry is frozen, gate the job on `is_paused()` separately.

Contract-side behaviour is pinned by `test_verified_only_lookup_*` in
`src/lib.rs`; expiry through the generated contract client is pinned by
`tests/verification_expiry.rs` (Issue #1080).

---

### `get_bot_status(github_username: String) -> Result<bool, ContractError>`

Returns the stored `is_bot` flag for a registered contributor. Read-only,
permissionless, and available while paused. Returns `NotInitialized` before
contract initialization and `NotRegistered` for a missing username.

```bash
stellar contract invoke --id $ID --network testnet \
  -- get_bot_status --github-username octocat
```

---

### `remove(caller: Address, github_username: String) -> Result<(), ContractError>`

Remove a registration.

| | |
|---|---|
| **Auth** | `caller` must sign; must be admin or registrant — see **Auth model** below |
| **Mutates** | Yes |
| **Errors** | `NotInitialized`, `Paused`, `NotRegistered`, `NotAuthorized` |
| **Events** | `RemovedEvent` |

**Registry hole policy (Issue #3)**: Removal creates a hole in the flat username
index, which is not compacted automatically. Wave exporters must not assume dense
indexes after removals. See [REGISTRY_INVARIANTS.md § Hole Policy](./REGISTRY_INVARIANTS.md#hole-policy)
for the exact semantics and [DASHBOARD_SYNC.md § Handling Removals](./DASHBOARD_SYNC.md#handling-removals)
for exporter guidance. The paginated export APIs (`get_registered_paginated`,
`get_public_paginated`) handle holes correctly and never skip or duplicate records.

```bash
# Self-removal (registrant signs)
stellar contract invoke --id $ID --source registrant --network testnet --send=yes \
  -- remove --caller G... --github-username octocat

# Admin removal
stellar contract invoke --id $ID --source admin --network testnet --send=yes \
  -- remove --caller G... --github-username octocat
```

**Auth model** (Issue #74 / Wave #75):

The authorization check is isolated in `TrustBridgeContract::require_remove_auth`
so it can be read, tested, and changed independently of the mutation logic:

```
caller == admin                    → allowed
caller == record.stellar_address   → allowed (registrant self-removal)
anything else                      → NotAuthorized
```

`caller.require_auth()` runs first — the host verifies the signature before the
policy check. `NotRegistered` is returned before auth when the username does not
exist in storage, so a caller cannot probe username existence by observing whether
they get `NotRegistered` or `NotAuthorized`.

**Error precedence:**

| Condition | Error |
|-----------|-------|
| Contract not initialized | `NotInitialized` |
| Contract paused | `Paused` |
| Username not registered | `NotRegistered` |
| Caller is not admin or registrant | `NotAuthorized` |

**Test coverage** (`src/lib.rs`, Issue #74 / Wave #75):

| Test | Path |
|------|------|
| `test_registrant_can_remove_own_record` | Success — registrant |
| `test_admin_can_remove_any_record` | Success — admin |
| `test_admin_can_remove_record_registered_by_another_user` | Success — admin removes different user's record |
| `test_third_party_cannot_remove` | Failure — `NotAuthorized`, record and count unchanged |
| `test_unknown_address_cannot_remove` | Failure — `NotAuthorized` for fresh address with no role |
| `test_remove_unregistered_username_fails` | Failure — `NotRegistered` |
| `test_remove_already_removed_username_fails` | Failure — `NotRegistered` on double removal |
| `test_remove_blocked_while_paused` | Failure — `Paused` |
| `test_remove_unverified_record_does_not_decrement_verified_count` | Invariant — verified count unchanged |
| `test_remove_verified_record_decrements_verified_count` | Invariant — verified count decremented |
| `test_readding_removed_user_increments_count` | Invariant — re-add starts fresh and unverified |

Stats invariant: partial removal decrements `total` only for the removed record
and decrements `verified` only when that removed record was verified. Removing
an unverified record while another verified record remains must leave
`verified` unchanged; this is covered by the Wave #46 regression test and
`test_remove_unverified_record_does_not_decrement_verified_count`.

Index-length invariant: after every `remove`, `get_stats().total` must equal
the length of the flat username index. Both are updated atomically in the same
transaction. See the **Index-Length Invariant** section in
[SECURITY.md](SECURITY.md#index-length-invariant) and the test suite in
`tests/integration.rs` (Issue #59 / Wave #60).

Empty-registry invariant (Issue #92): removing the **last** registered
contributor returns the registry to a clean empty state — `get_stats()`
reports `{total: 0, verified: 0}`, the username index is empty
(`get_all_registered`, `get_registered_page`, and the paginated export paths
all return zero records with `has_more: false`), and every lookup
(`get_address`, `has_record`) reports absence. No stale index entry or
non-zero counter survives. A subsequent registration on the now-empty
registry proceeds exactly as it would on a never-used one. Covered by
`test_remove_last_user_returns_registry_to_empty_state` in `src/lib.rs`.

---

### `batch_remove(caller: Address, usernames: Vec<String>) -> Result<BatchSummary, ContractError>`

Removes multiple registrations in a single invocation, collecting per-entry errors rather than aborting on the first failure.

This is the batched form of `remove`, intended for admin workflows that need to clean up many stale or disputed registrations efficiently. Doing that as N separate invocations costs N transactions, N signatures, and N rounds of ledger overhead — this is one.

| | |
|---|---|
| **Auth** | Admin |
| **Mutates** | Yes |
| **Errors** | `NotInitialized`, `Paused`, `InvalidBatchSize`, `NotAuthorized` |
| **Events** | One `RemovedEvent` per successfully removed contributor |

**Partial success is the point.** A username that cannot be removed (e.g., not registered) does not abort the batch; it is counted as a failure in the returned `BatchSummary` and the rest proceed. A cleanup of 100 contributors must not be lost wholesale because one entry was already removed.

Unlike the single `remove` function which allows registrants to self-remove, `batch_remove` is strictly admin-only.

**Registry hole policy (Issue #3)**: Batch removals create multiple holes in the
username index. Wave exporters must not assume the index remains dense. After a
batch remove, the flat index may have gaps where removed usernames were. See
[REGISTRY_INVARIANTS.md § Hole Policy](./REGISTRY_INVARIANTS.md#hole-policy) for
export implications and [DASHBOARD_SYNC.md § Handling Removals](./DASHBOARD_SYNC.md#handling-removals)
for the recovery procedure after detecting a hole.

| Outcome | Counted as | Notes |
|---------|------------|-------|
| Registered, caller is admin | `successful` | Record removed, `RemovedEvent` published |
| Not registered | `failed` | Skipped, batch continues |
| Caller not authorized | `failed` | The entire call fails with `NotAuthorized` if the caller is not the admin |

```bash
stellar contract invoke --id $ID --source admin --network testnet --send=yes \
  -- batch_remove --caller G... --usernames '["octocat","alice"]'
```

---

### `get_all_registered() -> Result<Vec<(String, Address)>, ContractError>`

Export the full registry. Admin-only.

| | |
|---|---|
| **Auth** | Admin |
| **Mutates** | No |
| **Errors** | `NotInitialized` |

```bash
stellar contract invoke --id $ID --source admin --network testnet \
  -- get_all_registered
```

For a repeatable JSON export (backups, dashboard migrations, audit
snapshots) that pages through `get_registered_paginated` instead of this
single-call export, see [Registry Export & Import](DEPLOYMENT.md#registry-export--import).

---

### `verify(caller: Address, github_username: String) -> Result<(), ContractError>`

Bulk export must not exceed Soroban resource limits on large registries.
`get_all_registered` remains available for small dumps; production sync jobs
should page.

### Limit constants (`src/storage.rs`)

| Constant | Value | Notes |
|----------|------:|-------|
| `DEFAULT_PAGE_LIMIT` | `20` | Applied when `limit == 0` by the registry export entrypoints |
| `MAX_PAGE_LIMIT` | `100` | Enforced by **clamping** (`limit.min(MAX_PAGE_LIMIT)`); over-limit does not error |
| `MAX_ROLE_PAGE_LIMIT` | `50` | Role enumeration is the deliberate exception: `limit == 0` means 50, not 20 |
| `BATCH_REMOVE_PROPOSAL_TTL_SECS` | `86_400` | Dual-control batch-remove proposal lifetime (24 h); expiry uses `>=` |

Justification: a single invoke that materializes more than ~100 registry
reads trips the ledger-entry footprint ceiling (see [Cost and
benchmarks](#cost-and-benchmarks)). Capping the page keeps each call inside
that budget while still allowing full export via a cursor loop.

**Recommended sizes:** use `20` for public dashboard polls, `50` (one
`CHUNK_SIZE` chunk) for indexer backfill and admin exports, and `100` only as
a measured ceiling. An oversized page fails the entire invocation with a
budget/footprint error; `limit > 100` is clamped to `100` rather than rejected.
See [BENCHMARK_BUDGETS.md](BENCHMARK_BUDGETS.md) for the budget model,
failure symptoms, and `make bench` reproduction commands.

**`limit = 0` (Issue #803).** `get_registered_paginated`,
`get_public_paginated`, `export_attestation`, `get_registered_page`, and
`get_pending_reverify` all treat `0` as `DEFAULT_PAGE_LIMIT` (20). The same
`0` still carries the normal failure semantics: a stale cursor is rejected
with `InvalidCursor`, an uninitialized registry returns `NotInitialized`, and
`get_pending_reverify` rejects an over-cap limit with `InvalidBatchSize`.
`get_role_holders` is the documented exception — it uses
`MAX_ROLE_PAGE_LIMIT` (50) for both its default and its cap.

### `ExportPage`

| Field | Type | Semantics |
|-------|------|-----------|
| `records` | `Vec<(String, ContributorRecord)>` | Current page |
| `next_cursor` | `Option<BytesN<8>>` | Opaque cursor for the next call, or `None` when done |
| `total` | `u32` | Live registration count |
| `has_more` | `bool` | `true` when another page exists |
| `merkle_root` | `BytesN<32>` | Merkle root over `records`, in page order (Issue #216) |

### Merkle root over an export page (Issue #216)

`merkle_root` lets a treasury or dashboard prove a specific
`(github_username, stellar_address, verified)` triple was present in a given
export page without republishing the whole registry, and lets anyone detect
an edited off-chain CSV copy of that page (its recomputed root would not
match the one the contract returned).

**Leaf encoding:**

```text
leaf = SHA256("trustbridge/export-leaf/v1:" || username_bytes || 0x00 || address_strkey_bytes || verified_byte)
```

- `username_bytes` — raw bytes of the entry's `github_username` exactly as it
  appears in `records` (its canonical, lowercased form — see
  [SECURITY.md § Username Case-Folding](SECURITY.md#5-username-case-folding-issue-194)).
- `0x00` — fixed separator between the username and address byte strings.
- `address_strkey_bytes` — raw bytes of `record.stellar_address`'s Stellar
  strkey (the `G...` string), not its internal binary encoding. On
  `get_public_paginated`, an unverified record's address is zeroed before this
  leaf is computed; on the admin endpoint it is the stored address.
- `verified_byte` — `0x01` if `record.verified`, else `0x00`. The verified
  flag is part of the leaf, so a proof attests to verification status at
  export time, not just membership.

`merkle_leaf_hash(github_username, stellar_address, verified) -> BytesN<32>`
is a read-only, no-auth contract call exposing this exact computation, so
off-chain tooling can check its own reimplementation against the on-chain one
before trusting proofs built from it.

**Tree construction:** a standard bottom-up binary tree,
`node = SHA256("trustbridge/export-node/v1:" || left || right)`, over the
page's leaves in page order. When a level has an odd number of nodes, the
last one is promoted to the next level **unchanged** — never duplicated or
re-hashed with itself. An empty page's root is 32 zero bytes; a one-record
page's root is that single leaf's hash unchanged (every level promotes it).

**Scope:** one root per page, not a historic accumulator over the registry's
lifetime, and no zero-knowledge proof — a verifier needs the leaf's plaintext
fields and a sibling-hash path, like any standard Merkle proof. See
`src/merkle.rs` for the reference implementation and
`tests/merkle_export.rs` for a worked inclusion proof (built independently of
the contract's own tree code) that verifies for a member and fails for a
non-member.

#### Known-answer vectors and offline script parity (Issue #981)

Fixed known-answer vectors in `src/merkle.rs` cover `empty_root`, `root_of`,
and `root_of_records` for 0, 1, 2, 3, 4, and 8 leaves (including odd-leaf
promotion). The committed fixture `tests/testdata/merkle_known_vectors.json`
uses the same six page sizes and golden records;
`scripts/verify_merkle_export.py` recomputes each page root from the fixture's
records and checks it against the captured `merkle_root`.
`tests/merkle_export.rs` runs that script against the fixture and asserts the
independent Rust implementation produces the same roots.

Reproduce:
`python3 scripts/verify_merkle_export.py tests/testdata/merkle_known_vectors.json`
(expected output: `Verified 6 page(s), 18 record(s): Merkle roots match`) and
`cargo test --test merkle_export`.

#### Cross-page Merkle root stability (Issue #619)

Merkle roots in `get_public_paginated` and exported record snapshots satisfy cross-page root stability:
- **Snapshot Determinism**: For a fixed, unchanged registry snapshot, reconstructing the exported records via sequential pagination yields an identical record sequence and identical full-export Merkle root regardless of the `limit` parameter or page boundary splits (e.g. limit 1, 2, 5, 10, or 50).
- **Page Offset and Window Stability**: When different page queries return the same underlying record set (such as tail pages where `limit >= remaining_records`), `ExportPage.merkle_root` is identical across calls.
- **Empty Tail and Single-Record Edge Cases**: An empty registry or a cursor past the end of the registry returns an empty record set with the canonical all-zero sentinel root (`[0u8; 32]`). A single-record page root is strictly equal to that single leaf's hash.
- **Mutation Sensitivity**: Removing a record invalidates prior roots and previous page cursors. Changing bot status via `set_bot_status` preserves leaf consistency under the v1 leaf schema.
- **Initialization Gate**: Uninitialized contract calls fail with `ContractError::NotInitialized` rather than returning an empty root.
- **Mid-export flag flips & Wave audit restart requirement**: `PENDING_REVERIFY_KEY` (`pend_rev`) and `is_bot` are not hashed into `leaf_hash`. In-place reverify/verification transitions (`register` address change, `execute_address_rotation`, `verify`, `batch_verify`, `verify_with_oracle_proof`, `revoke_verification`) do not bump `INDEX_GEN_KEY`, so cursors stay valid and each individual page's `merkle_root` still commits accurately to that page's returned `records` at its read ledger. However, multi-page walks are not snapshot-isolated across ledgers: if a flag flips on a record after its page was read (or between pages), pre-flip proofs fail against post-flip roots and a stitched export can diverge from a single-shot snapshot. For whole-registry Wave audits, operators must either pause writes during export or detect mid-export drift (`get_last_event_ledger()`, `get_stats()`, `export_attestation().ledger`) and restart from `cursor = None` (index-shifting `remove`/`rename` calls bump `INDEX_GEN_KEY` and enforce restart with `InvalidCursor`, code `52`). See [REGISTRY_INVARIANTS.md § Mid-export reverify flag changes](REGISTRY_INVARIANTS.md#mid-export-reverify-flag-changes-and-wave-audit-restart-requirement).

#### ExportPage layout compatibility

The checked-in golden layout at
`abi/export_page.layout.golden` is enforced by
`export_page_layout_preserves_golden_prefix`. Existing `ExportPage` fields must
keep their names, types, and order. New fields may be appended and remain
backward-compatible with existing dashboard parsers; inserting or reordering a
field is a breaking change.

To intentionally accept a breaking layout change, update the golden file in the
same commit, increment the ABI/schema version recorded in the release change,
and document the old and new field order in the pull request. The layout test
must pass with the updated golden before release.

### `get_registered_paginated(cursor: u32, limit: u32) -> Result<ExportPage, ContractError>`


### `set_oracle_allowlist(pubkeys: Vec<BytesN<32>>) -> Result<(), ContractError>`

Replaces the Ed25519 oracle public keys whose proofs
`verify_with_oracle_proof` accepts (Issue #584). An empty list disables oracle
verification. **Auth:** contract admin.

**Errors:** `NotInitialized`.

### `get_oracle_allowlist() -> Vec<BytesN<32>>`

Returns the current oracle allowlist (empty if never set). Read-only, no auth.

### `verify_with_oracle_proof(github_username: String, proof: OracleProof) -> Result<(), ContractError>`

Marks a registered username verified on the strength of an allowlisted
oracle's signature instead of an admin/Verifier call. `proof` is
`OracleProof { oracle_pubkey: BytesN<32>, message: Bytes, signature: BytesN<64>, expires_at: u64 }`,
and `message` must be exactly
`<github_username>:<stellar_address strkey>:<expires_at decimal>` for the
record's current `stellar_address` — see
[SECURITY.md](SECURITY.md#oracle-signed-proof-interface-signature-check).
`expires_at = 0` skips the expiry check (not recommended for production).
For a non-zero expiry, ledger time at or before `expires_at + 30` seconds
is accepted, including the exact boundary; a difference of 31 seconds or
more returns `OracleProofExpired` (60). The comparison uses saturating
subtraction to avoid overflow. The fixed 30-second grace is not configurable
and does not change the signed message. On success the record, counters,
`VerifiedEvent`, and audit log update exactly as for `verify`.

**Auth:** the registered `stellar_address`.

**Errors:** `NotInitialized`, `Paused`, `NotRegistered`, `ZeroAddress`,
`AddressMismatch` (62),
`OracleProofBadLayout` (58), `OracleProofNotAllowlisted` (59),
`OracleProofExpired` (60), `OracleProofBadSignature` (61), `AlreadyVerified`.
A well-formed signature that does not verify traps the invocation.

---

### `get_pending_reverify(offset: u32, limit: u32) -> Result<Vec<String>, ContractError>`

Lists canonical GitHub usernames flagged for re-verification after an address
change (`PENDING_REVERIFY_KEY`, Issue #587). Dashboard consumer flow and event
hooks: [DASHBOARD_SYNC.md § Consumer flow for pending reverify pages](DASHBOARD_SYNC.md#consumer-flow-for-pending-reverify-pages-issue-866).

| | |
|---|---|
| **Auth** | None (read-only; works while paused) |
| **Mutates** | No |
| **Errors** | `NotInitialized` (code `2`), `InvalidBatchSize` (code `14`), `NetworkMismatch` (code `30`) |
| **Events** | None emitted on `PENDING_REVERIFY_KEY` set/clear (see [EVENT_INDEXING.md](EVENT_INDEXING.md#pending-re-verification-signals-and-poll-api)) |
| **Returns** | `Vec<String>` — flagged usernames within the scanned window |
| **Pagination** | Offset-based over the registry index: scans entries `[offset, offset + limit)` |
| **Limit** | `0` → `DEFAULT_PAGE_LIMIT` (`20`); `> MAX_PAGE_LIMIT` (`100`) → `InvalidBatchSize` (`14`) |

The number of flag lookups is bounded by the effective limit, but the legacy
flat index footprint grows with registry size. A page may hold fewer matches
than requested (or none) while more remain. Advance `offset` by the effective
limit (20 if the supplied limit is 0) until it reaches `get_stats().total`.
Offsets at or beyond the index length return an empty page. Start with 20
and consult [scan budget guidance](BENCHMARK_BUDGETS.md#pending-reverify-scan-budgets-issue-856)
before increasing the page size. An empty registry returns an empty page. A name drops
out once `verify` / `batch_verify` clears its flag; `rename` moves the flag
to the new name.

Gas is bounded by `limit`, so a page may hold fewer than `limit` names (or
none) while more remain. Advance `offset` by `limit` until it reaches
`get_stats().total`. An empty registry or `offset >= total` returns an empty
page. A name drops out once `verify` / `batch_verify` /
`verify_with_oracle_proof` or `remove` clears its flag; `rename` moves the flag
to the new name. The flag is set on address change for a verified record
(`register`, `register_sponsored`, `execute_address_rotation`); a successful verify
removes the `"pend_rev"` storage key rather than writing `false`. Failed or
unauthorized verifies leave it set. Flagged usernames remain fully exportable:
the flag is advisory for Wave re-verification queues, **not** an export/attestation
gate (Issue #864). See
[STORAGE_KEYS.md § PENDING_REVERIFY_KEY lifecycle](STORAGE_KEYS.md#pending_reverify_key-lifecycle-issue-852).

**Indexer polling alternative:** Since setting or clearing the flag emits no
event, schedule a full poll independently of event delivery; for example, every
five minutes, adjusted for the desired detection latency and RPC budget. For
each sweep, start at offset zero, read `get_stats().total` and
`get_health_probes().index_gen`, then request pages with `limit = 100`. Advance
by 100 even when a page is empty, because pages are sparse. If `index_gen`
differs at the end, discard the partial scan and restart from zero. Reconcile
the indexed pending set only after a complete sweep. A page returns only
canonical usernames, e.g. `["alice", "octocat"]`. The subgraph
[README](subgraph/README.md) has the example schedule and cross-document
polling guidance.

#### Limit boundaries (Issue #847)

| Input | Behavior |
|-------|----------|
| `limit == 0` | Uses `DEFAULT_PAGE_LIMIT = 20`; a page holds at most 20 names and the next offset is 20 |
| `1 <= limit <= 100` | Scans at most `limit` index entries and returns the flagged subset |
| `limit == 100` | Largest accepted page (`MAX_PAGE_LIMIT = 100`) |
| `limit > 100`, including `u32::MAX` | Fails with `InvalidBatchSize` (code 14) before any scan; no partial page is returned |

An offset at or beyond the index length is an empty page. The limit is rejected
(not clamped) on this endpoint, unlike the other paginated export endpoints.
Unit tests in `src/storage.rs` cover 0, 100, 101 and `u32::MAX`. Operator risk:
a rejected oversized limit is a failed read-only call, not a cursor invalidation;
retry with `limit <= 100`.

#### Error codes & integrator notes for `get_pending_reverify`

| Code | Variant | Category | When raised | Integrator handling |
|---|---|---|---|---|
| `2` | `NotInitialized` | `Fatal` | Contract `initialize` has not been called | Verify `CONTRACT_ID` and run `initialize` before polling |
| `14` | `InvalidBatchSize` | `Fatal` | `limit > MAX_PAGE_LIMIT` (`100`) | Clamp client page size to `1..=100` (or pass `0` for default `20`) |
| `30` | `NetworkMismatch` | `Fatal` | Recorded network tag differs from the executing ledger's `network_id` | Re-point client to the matching Stellar network passphrase / RPC |

- **Non-error boundaries:** `limit == 0` falls back to `DEFAULT_PAGE_LIMIT` (`20`);
  `offset >= get_stats().total` (including `u32::MAX`) returns `Ok([])` via
  saturating arithmetic rather than `InvalidCursor` (code `52`); the read is
  unauthenticated (never `NotAuthorized`, code `3`) and pause-exempt (never
  `Paused`, code `7`).
- **Mid-scan index shifts:** Because `get_pending_reverify` uses offset
  pagination over the flat index, a concurrent `remove` or `rename` shifts later
  positions without returning `InvalidCursor`. Check
  `get_health_probes().index_gen` before and after multi-page walks and restart
  from `offset = 0` if `index_gen` changed.
- **No dedicated events:** `PENDING_REVERIFY_KEY` set/clear emits no event on
  chain; use `get_pending_reverify` as the authoritative Wave poll API (see
  [EVENT_INDEXING.md](EVENT_INDEXING.md#pending-re-verification-signals-and-poll-api)
  and [docs/subgraph/README.md](subgraph/README.md)).
- **Polling failures:** `NotInitialized` (2) is a contract-ID/initialization
  problem, not an empty queue; `InvalidBatchSize` (14) requires a limit at or
  below 100; `NetworkMismatch` (30) requires selecting the matching network.
  Correct the condition before resuming the poll; see
  [DASHBOARD_SYNC.md § Consumer flow for pending reverify pages](DASHBOARD_SYNC.md#consumer-flow-for-pending-reverify-pages-issue-866).

```bash
stellar contract invoke --id $ID --network testnet \
  -- get_pending_reverify --offset 0 --limit 20
```

---

### `get_health_probes() -> HealthProbes`

Pre-Wave operator probes: pause flag, admin presence, index generation
(Issue #668). See [`CONTRACT_HEALTH.md`](CONTRACT_HEALTH.md#pre-wave-probes-issue-668).

| | |
|---|---|
| **Auth** | None (read-only; works while paused) |
| **Mutates** | No |
| **Errors** | None — uninitialized reports `admin_set: false` |

Preferred for liveness/uptime alerting because it never errors. See
[CONTRACT_HEALTH.md → Choosing a probe & alert SLOs](CONTRACT_HEALTH.md#choosing-a-probe--alert-slos-issue-756).
Copy-paste post-deploy/upgrade operator sequence:
[DEPLOYMENT.md § Post-deploy health probe](DEPLOYMENT.md#post-deploy-health-probe-issue-863).

---

## Pagination API Selection Guide (Issue #302)

The contract exposes **three pagination APIs** for reading the registry. They
differ in authorization, return type, and intended use case. Choose the right
one for your integration:

| API | Auth | Return Type | Verified Field | Merkle Root | Use Case |
|-----|------|-------------|----------------|-------------|----------|
| **`get_registered_page`** | Admin | `Vec<(String, Address)>` | ❌ No | ❌ No | Legacy offset-based admin export |
| **`get_registered_paginated`** | Admin | `ExportPage` | ✅ Yes | ✅ Yes | Modern cursor-based admin export |
| **`get_public_paginated`** | None | `ExportPage` | ✅ Yes | ✅ Yes | Public dashboard/indexer sync |

### When to use each API

**Use `get_registered_paginated` when:**
- You are the contract admin or hold admin credentials
- You need full `ContributorRecord` metadata (verified, registered_at, is_bot)
- You need cursor-based pagination with opaque tokens
- You need merkle roots for page integrity verification
- You need export attestation support

**Use `get_public_paginated` when:**
- You are building a public dashboard or indexer
- You don't have admin credentials
- You need the verified flag per record (Issue #96)
- You need cursor-based pagination with opaque tokens
- You need merkle roots for page integrity verification
- Works during pause (Issue #294) — critical for indexer uptime

**Use `get_registered_page` when:**
- You need simple offset-based pagination (no cursors)
- You only need username + address (no verified field)
- You don't need merkle roots or export attestation
- Legacy tooling that predates cursor pagination (Issue #143)

**Migration path:** `get_registered_page` → `get_registered_paginated`. The
cursor-based API handles removals better (no silent skip/duplicate) and
includes full record metadata.

### Parity guarantees (Issue #302)

All three APIs guarantee:
- ✅ Empty registry returns empty result
- ✅ Single record returns that record
- ✅ Middle removal skips removed username (Issue #52)
- ✅ Last page detection (Issue #143)
- ✅ Works while paused (admin/public export is read-only)
- ✅ Multi-page walk visits every live username exactly once

Covered by `tests/pagination_parity.rs`.

---

### `get_registered_page(offset: u32, limit: u32) -> Result<Vec<(String, Address)>, ContractError>`

**Offset-based** admin export returning `(github_username, stellar_address)`
pairs. Older API — prefer `get_registered_paginated` for new integrations.

| | |
|---|---|
| **Auth** | Admin (`admin.require_auth()`) — unchanged by Issue #143 |
| **Mutates** | No |
| **Errors** | `NotInitialized`, `NotAuthorized` |
| **Returns** | `Vec<(String, Address)>` — username + address only |
| **Pagination** | Offset-based: `offset=0`, `offset=limit`, `offset=2*limit`, ... |
| **Limit** | `0` → `DEFAULT_PAGE_LIMIT`; `> MAX_PAGE_LIMIT` → clamped to `MAX_PAGE_LIMIT` |

**No verified field:** This API predates Issue #96 and does not include the
`verified` flag. If you need verification status per record, use
`get_registered_paginated` or `get_public_paginated`.

**No merkle root:** This API does not compute or return a merkle root over the
page. For integrity verification, use `get_registered_paginated`.

```bash
# Page 1 (offset 0)
stellar contract invoke --id $ID --source admin --network testnet \
  -- get_registered_page --offset 0 --limit 50

# Page 2 (offset 50)
stellar contract invoke --id $ID --source admin --network testnet \
  -- get_registered_page --offset 50 --limit 50
```

---

### `get_registered_paginated(cursor: Option<BytesN<8>>, limit: u32) -> Result<ExportPage, ContractError>`

**Cursor-based** admin export returning full `ContributorRecord` with
metadata. Modern API — prefer this over `get_registered_page`.

| | |
|---|---|
| **Auth** | Admin (`admin.require_auth()`) |
| **Mutates** | No |
| **Errors** | `NotInitialized`, `NotAuthorized`, `InvalidCursor` |
| **Returns** | `ExportPage` — full records + pagination metadata |
| **Pagination** | Cursor-based: opaque `BytesN<8>` tokens |
| **Limit** | `0` → `DEFAULT_PAGE_LIMIT`; `> MAX_PAGE_LIMIT` → clamped to `MAX_PAGE_LIMIT` |

**Includes verified field:** Each `ContributorRecord` has the `verified` flag,
so you know verification status without a second lookup (Issue #96).

**Merkle root included:** `ExportPage.merkle_root` is a SHA-256 commitment over
the page for integrity verification (Issue #216).

**Opaque cursors:** Never construct or parse `cursor` yourself. Always use
`None` to start, then pass back `next_cursor` from each page. Cursors become
invalid after registry mutations (removal) and fail with `InvalidCursor` (code
52). There is deliberately **one** reason code for decode failures: a
malformed/out-of-range offset and a wrong-generation cursor both return
`InvalidCursor`; clients must not expect distinct codes (Issue #859). Recovery
is always to restart from `cursor = None` and replay with idempotent upserts;
see [DASHBOARD_SYNC.md § Invalid cursor reason codes](DASHBOARD_SYNC.md#invalid-cursor-reason-codes-issue-859).

```bash
# Page 1 (cursor = None to start)
stellar contract invoke --id $ID --source admin --network testnet \
  -- get_registered_paginated --cursor null --limit 50

# Page 2 (cursor from page 1's next_cursor)
stellar contract invoke --id $ID --source admin --network testnet \
  -- get_registered_paginated --cursor '<opaque_bytes>' --limit 50
```

---

### `get_public_paginated(cursor: Option<BytesN<8>>, limit: u32) -> Result<ExportPage, ContractError>`

**Cursor-based public export** with no auth required. Same `ExportPage` shape
as `get_registered_paginated` — dashboards and indexers get the verified flag
without admin credentials (Issue #96).

| | |
|---|---|
| **Auth** | None — permissionless |
| **Mutates** | No |
| **Errors** | `NotInitialized` |
| **Returns** | `ExportPage` — full records + pagination metadata |
| **Pagination** | Cursor-based: opaque `BytesN<8>` tokens |
| **Limit** | `0` → `DEFAULT_PAGE_LIMIT`; `> MAX_PAGE_LIMIT` → clamped to `MAX_PAGE_LIMIT` |

**Works while paused (Issue #294):** Public read must stay available during
maintenance or security pauses so indexers don't fall behind. Previously this
returned `Paused`; that gate was removed.

**Includes verified field:** Same full `ContributorRecord` as the admin API —
no second lookup needed to know who is verified. For unverified records the
public API zeroes both `stellar_address` and `payout_address`; the returned
`merkle_root` commits to those zeroed values. Therefore, roots from the public
and admin endpoints can differ for the same page window. Recompute each root
from the records returned by that endpoint.

**Cursors interchangeable:** A cursor from `get_registered_paginated` can be
passed to `get_public_paginated` and vice versa — both read the same index.

```bash
# Page 1 (cursor = None to start, no auth)
stellar contract invoke --id $ID --network testnet \
  -- get_public_paginated --cursor null --limit 50

# Page 2 (cursor from page 1's next_cursor)
stellar contract invoke --id $ID --network testnet \
  -- get_public_paginated --cursor '<opaque_bytes>' --limit 50
```

---

### Consumer loop (cursor-based APIs)

```text
cursor ← None
repeat:
  page ← get_registered_paginated(cursor, limit)   # or get_public_paginated
  process(page.records)
  if not page.has_more:
    stop
  cursor ← page.next_cursor
```

Exhaustion is when `has_more == false` (equivalently, `next_cursor == None`).

Boundary tests: `test_paginated_export_at_max_page_limit`,
`test_paginated_export_over_max_page_limit_clamps` in `src/lib.rs`.

---

### `config_verification(caller: Address, attestation: Symbol, expires_in: u64, threshold: u32) -> Result<(), ContractError>`

Stores the verification configuration parameters (attestation symbol, expiration window, and threshold). Can only be called once by the contract admin. Emits `VerificationConfiguredEvent` on success.

| | |
|---|---|
| **Auth** | Admin |
| **Mutates** | Yes |
| **Events** | `VerificationConfiguredEvent` |
| **Errors** | `NotInitialized`, `Paused`, `NotAuthorized`, `AlreadyInitialized` |

```bash
stellar contract invoke --id $ID --source admin --network testnet --send=yes \
  -- config_verification --caller G... --attestation github_att --expires-in 3600 --threshold 2
```

---

### `get_verification_config() -> Option<VerificationConfig>`

Returns the stored verification configuration (`attestation`, `expires_in`, `threshold`), or `None` if `config_verification` has not been called yet. Read-only; no auth required.

---

### `verify(caller: Address, github_username: String) -> Result<(), ContractError>`

Admin-gated page of `(github_username, stellar_address)` pairs, for large
registries where `get_all_registered` would exceed the per-invocation
footprint limit. Same shape as `get_all_registered` — no `verified` flag; use
`get_registered_paginated` for that.

| | |
|---|---|
| **Auth** | Admin |
| **Mutates** | No |
| **Errors** | `NotInitialized` |

---

### `get_registered_paginated` / `get_public_paginated` (cursor-based export)

Documented once under [Pagination API Selection
Guide](#pagination-api-selection-guide-issue-302):
`get_registered_paginated(cursor: Option<BytesN<8>>, limit)` (admin) and
`get_public_paginated(cursor: Option<BytesN<8>>, limit)` (permissionless).
Cursors are opaque `BytesN<8>` tokens — never construct or parse one yourself;
start from `None` and pass back each page's `next_cursor`. A cursor issued
before a registry removal fails with `InvalidCursor` (see
`tests/cursor_pagination.rs` and the soak notes in
`docs/REGISTRY_INVARIANTS.md`). `limit = 0` defaults to `DEFAULT_PAGE_LIMIT`
(20); values above `MAX_PAGE_LIMIT` (100) clamp down to it. `next_cursor` is
`Some` while `has_more` is true; pass it back as `cursor` to continue.

```bash
stellar contract invoke --id $ID --source admin --network testnet \
  -- get_registered_paginated --cursor null --limit 50
stellar contract invoke --id $ID --network testnet \
  -- get_public_paginated --cursor null --limit 50
```

---

### `verify(caller: Address, github_username: String) -> Result<(), ContractError>`

Mark a contributor as verified after off-chain GitHub identity confirmation.

Admin authorization is authoritative. The `caller` argument must be the admin or an address granted `Role::Verifier` via `set_role`. A registrant **cannot** self-verify.

| | |
|---|---|
| **Auth** | Admin **or** any address assigned `Role::Verifier` |
| **Caller arg** | `caller: Address` — must be the admin or a `Verifier`-role holder |
| **Mutates** | Yes |
| **Errors** | `NotInitialized`, `NotRegistered`, `AlreadyVerified`, `NotAuthorized` |
| **Events** | `VerifiedEvent` |

The `caller` argument is required so the contract can validate which identity
signed the transaction. Both the admin and any address granted `Role::Verifier`
via `set_role` may call this function. An address without either role returns
`NotAuthorized`. Calling `verify` on a `github_username` that has never been
registered returns `NotRegistered` rather than creating a record (Issue #57);
`revoke_verification` guards the same way (see tests in `src/lib.rs` and
`tests/integration.rs`).

```bash
# Admin calling verify (authoritative example)
stellar contract invoke --id $ID --source admin --network testnet --send=yes \
  -- verify --caller G... --github-username octocat
```

---

### `batch_verify(caller: Address, usernames: Vec<String>) -> Result<BatchSummary, ContractError>`

Verify many contributors in a single invocation — the batched form of `verify`,
for the dashboard-sync workflow where an off-chain job confirms a page of GitHub
identities at once. Doing that as N separate invocations costs N transactions,
N signatures and N rounds of ledger overhead; this is one.

| | |
|---|---|
| **Auth** | Admin **or** any address assigned `Role::Verifier` |
| **Mutates** | Yes |
| **Errors** | `NotInitialized`, `Paused`, `InvalidBatchSize`, `NotAuthorized` |
| **Events** | One `VerifiedEvent` per newly verified contributor |
| **Since** | 1.1.0 — gate on `Version::supports_batch_verify` |

**Partial success is the point.** A username that cannot be verified does not
abort the batch; it is counted as a failure and the rest proceed. A sync of 100
contributors must not be lost wholesale because one entry was removed or already
verified since the off-chain job built its list.

| Outcome | Counted as | Notes |
|---|---|---|
| Registered and unverified | `successful` | Record updated, `VerifiedEvent` published |
| Not registered | `failed` | Skipped, batch continues |
| Already verified | `failed` | Skipped — idempotent, so re-runs are safe |

Inspect the returned `BatchSummary`: a `success_rate` below 100 means some
entries need attention, **not** that the batch failed. The errors listed above
are the only conditions that abort the whole call, and all of them invalidate
every entry rather than a single one.

`verified` is incremented per newly verified item, and `vcount` stays consistent with successful items.

```bash
stellar contract invoke --id $ID --source admin --network testnet --send=yes \
  -- batch_verify --caller G... --usernames '["octocat","alice","bob-smith"]'
```

---

### `revoke_verification(caller: Address, github_username: String, reason_code: u32) -> Result<(), ContractError>`

Revoke verification for a registered contributor.

Admin authorization is authoritative. The `caller` argument must be the admin or an address granted `Role::Verifier` via `set_role`. A registrant **cannot** revoke another's verification.

| | |
|---|---|
| **Auth** | Admin **or** any address assigned `Role::Verifier` |
| **Caller arg** | `caller: Address` — must be the admin or a `Verifier`-role holder |
| **Mutates** | Yes |
| **Errors** | `NotInitialized`, `Paused`, `InvalidReasonCode`, `NotRegistered`, `NotVerified`, `NotAuthorized` |
| **Events** | `VerificationRevokedEvent` |

Like `verify`, the `caller` argument enables on-chain role enforcement. Only the contract admin or a `Verifier`-role holder may revoke verification. An `Upgrader`-role holder or an address with no role returns `NotAuthorized`.

**Mainnet incident response:** prefer this method over `remove` when the goal
is to stop trust quickly. Operator runbook (detect → revoke → notify → audit
export): [ADMIN_RUNBOOK.md](ADMIN_RUNBOOK.md#mainnet-incident-emergency-verification-revoke).
Threat-model notes: [SECURITY.md](SECURITY.md#mainnet-verification-revoke-incidents).

```bash
# Admin revoking verification (authoritative example)
stellar contract invoke --id $ID --source admin --network testnet --send=yes \
  -- revoke_verification --caller G... --github-username octocat --reason-code 1
```

`reason_code` is emitted in `VerificationRevokedEvent` and must be one of the
codes documented in [`RevokeReason`](#revokereason-u32-discriminant): `1`–`6`
or `99`.

**Verify → revoke → verify cycle (Issue #95).** `verify` and
`revoke_verification` can be applied to the same username repeatedly without
corrupting counters or storage: revoking decrements `verified`, and a
subsequent `verify` succeeds and publishes a fresh `VerifiedEvent`. Only the
`verified` flag and the `verified` counter change across the cycle — the
record's `stellar_address` and `registered_at` are untouched. A `verify` call
with no intervening `revoke_verification` still fails `AlreadyVerified`, even
after the record has already been through one full cycle. Covered by
`test_issue_95_verify_revoke_verify_cycle` and
`test_issue_95_double_verify_without_revoke_fails_mid_cycle` in `src/lib.rs`.

---

### `set_verify_limit(limit: u32) -> Result<(), ContractError>`

Configure the per-ledger verify/revoke rate limit for non-admin callers (Issue #292).

This caps the number of verify/revoke operations a single Verifier or Revoker can
perform per ledger, preventing event-stream bloat and instruction-budget exhaustion
during Wave verification bursts.

| | |
|---|---|
| **Auth** | Admin only |
| **Mutates** | Yes (instance storage) |
| **Errors** | `NotInitialized`, `NotAuthorized` |
| **Since** | Contract includes rate limiting from initial release |

**Rate limit semantics:**
- Counter is keyed per actor address **and** per ledger sequence
- **Resets automatically on new ledger**: When ledger sequence advances, the first
  call in the new ledger sees a stale sequence and resets the counter to 0
- `verify`, `revoke_verification`, and `batch_verify` each spend 1 unit per username
- Setting `limit = 0` **disables rate limiting entirely**
- Default when unset: `DEFAULT_VERIFIES_PER_LEDGER` = 20 units per ledger (~4/sec at 5s ledgers)

**Admin bypass:** The admin is **always exempt** from rate limits. Incident response
must not be throttled. Rate checks only apply to `Role::Verifier` and `Role::Revoker`
holders.

**Cross-ledger behavior:** There is no carry-over between ledgers. A verifier that
hits the limit at the end of ledger N can immediately verify again when ledger N+1
closes, as the counter resets to 0 on ledger rollover.

```bash
# Set rate limit to 50 verify/revoke operations per ledger
stellar contract invoke --id $ID --source admin --network testnet --send=yes \
  -- set_verify_limit --limit 50

# Disable rate limiting entirely (use with caution)
stellar contract invoke --id $ID --source admin --network testnet --send=yes \
  -- set_verify_limit --limit 0
```

---

### `get_verify_limit() -> u32`

Returns the currently configured per-ledger verify/revoke rate limit.

| | |
|---|---|
| **Auth** | None (read-only) |
| **Mutates** | No |
| **Returns** | `u32` — the active limit, or `DEFAULT_VERIFIES_PER_LEDGER` (20) if never set |

Returns the stored limit when the admin has explicitly set one (including 0, which
means disabled), otherwise returns `DEFAULT_VERIFIES_PER_LEDGER` (20).

```bash
stellar contract invoke --id $ID --network testnet \
  -- get_verify_limit
```

---

### `extend_registry_ttl(usernames: Vec<String>) -> Result<u32, ContractError>`

Extends the time-to-live (TTL) for persistent storage entries of multiple
registered usernames. Returns the count of successfully extended records.

This is the on-chain keeper endpoint: an off-chain job periodically calls this
to prevent registered records from being archived when their TTL drops below
the Soroban host's minimum threshold (~30 days of remaining TTL).

| | |
|---|---|
| **Auth** | None — permissionless by design |
| **Mutates** | TTL only (no state changes beyond bumping TTL) |
| **Errors** | `NotInitialized`, `InvalidBatchSize` |
| **Returns** | `u32` — count of usernames that were found and extended |
| **Since** | 1.0.0 |

**Permissionless access.** Any caller can extend TTL for any username. This is
intentional: the keeper is not privileged, and allowing any address to help
keep the registry alive reduces operational single points of failure. The
operation is read-like (no state mutation beyond TTL extension), so there is
no griefing risk.

**Batch size limits:**
- Minimum: 1 username (empty list fails with `InvalidBatchSize`)
- Maximum: **100 usernames** (`BatchConfig::default().max_batch_size`)
- Exceeding the limit fails with `InvalidBatchSize` (error code 14)

The 100-username cap is higher than write operations (`batch_verify`,
`batch_remove` use 25) because TTL extension is cheap — just a persistent
`.extend_ttl()` call with no record deserialization, event publishing, or
audit logging.

**Partial success:** If a username in the batch is not registered (e.g.
removed since the keeper's list was built), it is silently skipped and not
counted in the returned total. This is by design — the keeper's off-chain
list can lag behind on-chain removals, and failing the entire batch over one
stale entry would be worse than skipping it.

**Idempotent:** Extending TTL for a username that was recently extended is
safe and succeeds again. The host TTL is simply bumped to `current_ledger +
TTL_BUMP` each time.

**Works while paused:** Unlike state-mutating functions, `extend_registry_ttl`
remains available when the contract is paused, so the keeper can continue
extending TTL during a maintenance window.

```bash
# Keeper extending TTL for cold records
stellar contract invoke --id $ID --source keeper --network testnet --send=yes \
  -- extend_registry_ttl --usernames '["alice","bob","carol"]'
```

**Keeper implementation notes:**
1. Read the full registry via `get_public_paginated` (permissionless) or
   `get_registered_paginated` (admin-only)
2. Identify usernames with remaining TTL below a threshold (e.g. 30 days)
3. Batch them into groups of up to 100 and call `extend_registry_ttl`
4. Budget XLM for keeper fees based on registry size and cadence

See [STORAGE_RENT.md](STORAGE_RENT.md#keeper-implementation) for the complete
keeper workflow and cost estimation.

---

### `set_bot_status(caller: Address, github_username: String, is_bot: bool) -> Result<(), ContractError>`

Sets the bot-account status flag on a contributor record.

| | |
|---|---|
| **Auth** | `caller` must sign; must be admin or registrant |
| **Mutates** | Yes |
| **Errors** | `NotInitialized`, `NotRegistered`, `NotAuthorized` |
| **Events** | `BotStatusChangedEvent` |

```bash
# Registrant setting own bot flag
stellar contract invoke --id $ID --source registrant --network testnet --send=yes \
  -- set_bot_status --caller G... --github-username octocat --is_bot true

# Admin setting bot flag
stellar contract invoke --id $ID --source admin --network testnet --send=yes \
  -- set_bot_status --caller G... --github-username octocat --is_bot true
```

---

### `get_verified_count() -> u32`

Returns the number of **currently** verified registrations. This figure drops
when a verification is revoked. For "how many were ever verified", read
[`get_ever_verified_count`](#get_ever_verified_count---u32) instead.

| | |
|---|---|
| **Auth** | None |
| **Mutates** | No |

**Parity invariant (Issue #90):** `get_verified_count()` always equals
`get_stats().verified`, and both always equal the number of stored records
with `verified == true`. This holds after every path that touches
verification state — `register` (including an address-change re-register),
`verify`, `revoke_verification`, and `remove` — including on an empty
registry and across repeated verify/revoke cycles. See
[REGISTRY_INVARIANTS.md#verification](REGISTRY_INVARIANTS.md#verification)
and `test_verified_count_parity_across_all_mutation_paths` in `src/lib.rs`.

```bash
stellar contract invoke --id $ID --source deployer --network testnet \
  -- get_verified_count
```

---

### `get_ever_verified_count() -> u32`

Returns how many verifications have ever been granted, including any since
revoked (Issue #229). Monotonic: it never decreases.

| | |
|---|---|
| **Auth** | None |
| **Mutates** | No |

`get_verified_count()` answers "who is verified right now" and moves in both
directions; this answers "how many did we ever verify" and only climbs. A
contributor verified, revoked, and verified again counts twice here — the
counter records verification events, not distinct contributors.

Instances deployed before this counter existed have no stored value and report
the live verified count instead of zero, which is the tightest lower bound the
contract can still prove after the fact.

```bash
stellar contract invoke --id $ID --source deployer --network testnet \
  -- get_ever_verified_count
```

---

### `get_stats() -> Stats`

Returns `{ total, verified, ever_verified }` registration counts.

`verified` is the live count and falls on revoke; `ever_verified` is the
monotonic historical count described above. `total` is the number of
registered contributors.

| | |
|---|---|
| **Auth** | None |
| **Mutates** | No |

```bash
stellar contract invoke --id $ID --source deployer --network testnet \
  -- get_stats
```

---

### `pause() -> Result<(), ContractError>`

Pauses all state-mutating contract operations. Admin-only.

Paste-ready CLI + Stellar Lab recipes for this and every other admin op:
[ADMIN_RUNBOOK.md § Stellar Lab & CLI invoke recipes](ADMIN_RUNBOOK.md#stellar-lab--cli-invoke-recipes).

---

### `unpause() -> Result<(), ContractError>`

Unpauses state-mutating contract operations. Admin-only.

---

### `is_paused() -> bool`

Returns true if contract mutations are currently paused.

---

### `set_role(target: Address, role: Role) -> Result<(), ContractError>`

Assigns an administrative or operational role (`Admin`, `Upgrader`, `Verifier`). Admin-only.

---

### `remove_role(target: Address) -> Result<(), ContractError>`

Revokes a role from an address. Admin-only. Also clears the role's expiry and any
pending timelocked grant.

This is the **cleanup path for expired grants**. Expiry is lazy, so a lapsed grant
stays in storage until `remove_role` deletes it.

**Idempotent (Issue #752):** calling it again for the same address, or for an
address that never held a role, returns `Ok(())` and emits **no** event. Cleanup
jobs can re-run safely.

| Call | Result | Events |
|---|---|---|
| On an active, expired, or pending (timelocked) grant | `Ok(())`, storage cleared | 1 × `RoleRevokedEvent` |
| Again, with nothing left to remove | `Ok(())`, no change | none |
| While paused | `Err(Paused)`, grant untouched | none |
| Without admin auth | auth error, grant untouched | none |

---

### `get_role(address: Address) -> Option<Role>`

Queries assigned role for an address.

---

### `set_cooldown(cooldown_seconds: u64) -> Result<(), ContractError>`

Configures the WASM upgrade timelock cooldown period in seconds. Admin-only.

---

### `get_cooldown() -> u64`

Returns the current WASM upgrade timelock cooldown period in seconds.

---

### `add_verifier(verifier: Address, expires_at: u64) -> Result<(), ContractError>`

Adds `verifier` to the campaign allowlist and grants it `Role::Verifier`
(Issue #293). Admin-only. This — together with `remove_verifier` — is the
**only** way to mutate the allowlist: the `set_verifier_allowlist` helper in
`src/storage.rs` is internal-only and not an on-chain entrypoint
(Issue #638; see `docs/SECURITY.md`).

- **Cap:** at most `MAX_VERIFIERS` (10) concurrently active members. A new
  address over the cap → `VerifierAllowlistFull`. Expired entries are pruned
  before the check, so a lapsed member never blocks a new one.
- **Expiry:** `expires_at` is a ledger timestamp after which the entry stops
  authorizing `verify` / `batch_verify`. `0` = no expiry. A non-zero value not
  in the future → `VerifierExpiryInPast`.
- **Refresh:** calling again for an address already listed updates its
  `expires_at` in place and does **not** consume another slot.
- **`set_role` interaction:** composes, does not duplicate. `add_verifier` also
  calls `set_role(verifier, Verifier)`. **Once the allowlist has been populated
  at least once**, `verify` / `batch_verify` require the caller to be an
  *active* allowlist member — a bare `set_role(Verifier)` grant is no longer
  sufficient. Before the first `add_verifier` call the contract stays in pure
  role-based mode (backward compatible). There is only one expiry mechanism in
  the contract — this one.

| **Errors** | `NotInitialized`, `Paused`, `NotAuthorized`, `VerifierExpiryInPast`, `VerifierAllowlistFull` |

---

### `remove_verifier(verifier: Address) -> Result<(), ContractError>`

Removes `verifier` from the allowlist and revokes its `Role::Verifier`.
Admin-only. Not listed → `VerifierNotAllowlisted`.

| **Errors** | `NotInitialized`, `Paused`, `NotAuthorized`, `VerifierNotAllowlisted` |

---

### `get_verifiers() -> Vec<VerifierAllowEntry>`

The allowlist as `{ address, expires_at, added_at }` entries, including any that
have expired but not yet been pruned. Read-only; no auth.

---

### `is_active_verifier(verifier: Address) -> bool`

`true` if `verifier` is on the allowlist and not expired as of the current
ledger. Read-only; no auth.

---

### `verifier_slots_remaining() -> u32`

Allowlist slots free before the `MAX_VERIFIERS` cap, counting only active
(non-expired) members. Read-only; no auth.

---

### `prune_expired_verifiers() -> Result<u32, ContractError>`

Drops every expired allowlist entry, returning how many were removed. Callable
by anyone — it only removes entries that are already inactive.

| **Errors** | `NotInitialized` |

---

### `get_version() -> (u32, u32, u32)`

Returns contract version tuple `(major, minor, patch)`.

---

### `upgrade(new_wasm_hash: BytesN<32>) -> Result<(), ContractError>`

Upgrades the executable WASM bytecode of the contract. Subject to admin
authentication and the upgrade timelock cooldown.

| | |
|---|---|
| **Auth** | Admin |
| **Mutates** | Yes |
| **Errors** | `NotInitialized`, `Paused`, `CooldownActive`, `UnattestedWasm`, `AttestationExpired` |
| **Events** | `UpgradedEvent` |

Records a `WasmProvenance` entry for the new hash: what it replaced, who
authorised it, when, at what version, and whether it had been attested. The
record is written *before* the executable is swapped — afterwards the code
answering the question is the new binary, and what it replaced would be lost.

---

### `attest_upgrade(wasm_hash: BytesN<32>, expires_at: u64) -> Result<(), ContractError>`

Declare in advance the WASM hash you intend to deploy. Admin-only.

| | |
|---|---|
| **Auth** | Admin |
| **Mutates** | Yes |
| **Errors** | `NotInitialized`, `AttestationExpired` (if `expires_at` is not in the future) |
| **Events** | `UpgradeAttestedEvent` |

**Optional two-step upgrade.** While an attestation is live, `upgrade` accepts
only the hash it names — so a compromised admin key cannot swap in a different
binary at the moment of the upgrade without first publishing that intent
on-chain, ahead of time, where watchers can see it.

| Situation | `upgrade` behaviour |
|---|---|
| No attestation published | Proceeds as before — attestation is opt-in |
| Attestation matches, unexpired | Proceeds; attestation is consumed; `attested: true` in provenance |
| Attestation expired | Fails `AttestationExpired`; the stale record is cleared so a retry is not blocked |
| Hash does not match | Fails `UnattestedWasm`; the attestation is **left in place**, since a mismatch may be an attacker substituting a binary and clearing it would let a second attempt through unchecked |

Attestations are **single-use** — one upgrade, not a standing permission for
that hash. `expires_at` is mandatory for the same reason: an attestation that
never lapsed would be a standing authorisation, which is worse than none.

Publishing a new attestation replaces any existing one.

```bash
stellar contract invoke --id $ID --source admin --network testnet --send=yes \
  -- attest_upgrade --wasm-hash <hex> --expires-at 1893456000
```

---

### `clear_attestation() -> Result<(), ContractError>`

Withdraw a pending attestation. Admin-only. The escape hatch for one published
in error — without it the admin would have to wait out the expiry before
upgrading to any other hash.

| | |
|---|---|
| **Auth** | Admin |
| **Mutates** | Yes |
| **Errors** | `NotInitialized` |
| **Events** | `AttestationClearedEvent` (only if an attestation was actively stored) |

`AttestationClearedEvent` carries `wasm_hash: BytesN<32>` as its second topic,
then `expires_at: u64` and `timestamp: u64` in the event value. See
[EVENT_INDEXING.md](EVENT_INDEXING.md#attestationclearedevent-payload) for the
decoder and dashboard handling notes.

---

### `get_attestation() -> Option<WasmAttestation>`

Returns the pending attestation, if any. Returned regardless of expiry, since
seeing a lapsed attestation is what explains a rejected upgrade.

| | |
|---|---|
| **Auth** | None |
| **Mutates** | No |

---

### `get_provenance() -> Option<WasmProvenance>`

Returns the provenance of the currently deployed WASM. `None` on an instance
that has never been upgraded.

| | |
|---|---|
| **Auth** | None |
| **Mutates** | No |

```bash
stellar contract invoke --id $ID --source deployer --network testnet \
  -- get_provenance
```

---

### `migrate(new_version: (u32, u32, u32)) -> Result<(), ContractError>`

Updates the contract schema version following a WASM upgrade. Target version must be strictly higher than current version. Admin-only.

---

## Events

All events are defined with `#[contractevent]` and include a topic field for filtering.

For idempotent handling of these events by indexers — replays, gaps, and
duplicate deliveries of `RegisteredEvent` / `VerifiedEvent` /
`VerificationRevokedEvent` / `RemovedEvent` — see
[DASHBOARD_SYNC.md — Event Idempotency & Replay Handling](DASHBOARD_SYNC.md#event-idempotency--replay-handling).

### RegisteredEvent

```
topics: ["registered_event", github_username]
data:   { stellar_address, timestamp, sponsor: Option<Address>, domain: EventDomain }
```

`domain` was added in 1.1.0 (Issue #373) for parity with `VerifiedEvent` /
`RemovedEvent`; indexers can now attribute registrations to a deployment
without out-of-band configuration.

### BotStatusChangedEvent

```
topics: ["bot_status_changed_event", github_username]
data:   { is_bot: bool, actor: Address, timestamp, domain: EventDomain }
```

Emitted by `set_bot_status` (Issue #374) every time the `is_bot` flag is
written. `actor` is the admin or registrant that made the call. Covered by
`test_set_bot_status_emits_event`.

### RemovedEvent

```
topics: ["removed_event", github_username]
data:   { stellar_address, timestamp }
```

`RemovedEvent` is the only signal an indexer receives that a record is gone, so
its payload is treated as a compatibility surface:

- `github_username` is a **topic**, so subscribers can filter server-side.
- `stellar_address` is the address that was registered at removal time, and
  `timestamp` is the ledger timestamp of the removal — together they let a
  consumer reconstruct the retired record without a follow-up read.
- A **failed** `remove` (wrong caller, unknown username) publishes no event.

`test_removed_event_payload_is_complete` asserts the full published event
against a fully-specified `RemovedEvent`, plus the topic count and topic symbol
independently, so renaming the event or dropping a field fails the build rather
than silently breaking every subscriber's filter.
`test_removed_event_not_published_on_failed_remove` covers the failure path.

### VerifiedEvent

```
topics: ["verified_event", github_username]
data:   { stellar_address, timestamp }
```

`VerifiedEvent` is the primary signal an indexer uses to learn that a
contributor's GitHub identity has been confirmed. Its payload is a
compatibility surface: any rename of the topic symbol, reorder of topics,
or change to the data fields silently breaks every downstream subscriber.

The following tests in `src/lib.rs` pin the full payload (Issue #64 / Wave #65):

| Test | What it checks |
|------|----------------|
| `test_verified_event_payload_is_complete` | Full event list matches: topic symbol `"verified_event"`, `github_username` topic, `stellar_address` and `timestamp` in data |
| `test_verified_event_not_published_on_already_verified` | **Failure path**: `AlreadyVerified` must not publish an event |
| `test_verified_event_not_published_on_unregistered_username` | **Failure path**: `NotRegistered` must not publish an event |
| `test_verified_event_carries_current_stellar_address` | Event carries the address current at verify time, not a stale pre-update address |

### VerificationRevokedEvent

```
topics: ["verification_revoked_event", github_username]
data:   { stellar_address, timestamp, reason_code }
```

Mirrors `VerifiedEvent`. Indexers subscribe to both and reconcile verified
state from the event stream, so `VerificationRevokedEvent` is the same
compatibility surface.

| Test | What it checks |
|------|----------------|
| `test_verification_revoked_event_payload_is_complete` | Full event list matches: topic symbol, `github_username` topic, `stellar_address`, `timestamp`, and `reason_code` in data |
| `test_verification_revoked_event_not_published_on_not_verified` | **Failure path**: `NotVerified` must not publish an event |

### VerificationConfiguredEvent

```
topics: ["verification_configured_event", admin]
data:   { attestation, expires_in, threshold, timestamp }
```

Emitted by `config_verification` on the (one-time) successful write of the
verification parameters. The same values are readable afterwards via
`get_verification_config`.

| Test | What it checks |
|------|----------------|
| `test_config_verification_emits_event_and_getter_reflects_it` | Full event payload/topics match, and `get_verification_config` returns the values just configured |

### UpgradedEvent

```
topics: ["upgraded_event", new_wasm_hash]
data:   { version, timestamp }
```

### PausedEvent / UnpausedEvent

```
topics: ["paused_event" / "unpaused_event", admin]
data:   { timestamp }
```

### RoleGrantedEvent

```
topics: ["role_granted_event", address]
data:   { role, admin, timestamp }
```

`RoleGrantedEvent` is emitted when an admin assigns a role to an address.
Subscribers can filter on the `address` topic to track role changes for a
specific identity.

### RoleRevokedEvent

```
topics: ["role_revoked_event", address]
data:   { admin, timestamp }
```

`RoleRevokedEvent` is emitted when an admin revokes a role from an address
(`remove_role`, `remove_verifier`). Like `RoleGrantedEvent`, the `address` topic
lets indexers filter server-side.

**Indexer expectation (Issue #752):** one `RoleRevokedEvent` per actual removal.
Re-running `remove_role` on an already-cleaned address emits nothing, and a second
`remove_verifier` fails with `VerifierNotAllowlisted`, also without an event. So
indexers never see duplicate revocations from repeated cleanup.
`prune_expired_verifiers` emits no events. Its `u32` return value is the number of
expired allowlist entries it dropped (`0` on a re-run).
Note that `role` is **not** present in the data payload — a consumer that needs
the previous role must track it from the corresponding `RoleGrantedEvent`.

---

### AdminTransferProposedEvent (Issue #195)

```
topics: ["admin_transfer_proposed_event", new_admin]
data:   { proposed_by, executable_at, timestamp }
```

Emitted when `propose_admin_transfer` is called. `new_admin` is indexed as a
topic for efficient filtering. `executable_at` is the earliest timestamp at
which `execute_admin_transfer` may succeed.

### AdminTransferCancelledEvent (Issue #195)

```
topics: ["admin_transfer_cancelled_event", cancelled_by]
data:   { timestamp }
```

Emitted when the current admin cancels a pending transfer proposal.

### AdminTransferExecutedEvent (Issue #195)

```
topics: ["admin_transfer_executed_event", new_admin]
data:   { old_admin, timestamp }
```

Emitted when the proposed new admin successfully accepts the transfer. After
this event `ADMIN_KEY` points at `new_admin`.

---

### WasmStagedEvent (Issue #300)

```
topics: ["wasm_staged_event", wasm_hash]
data:   { staged_by, timestamp }
```

Emitted when an admin or Upgrader stages a WASM hash ahead of an upgrade via
`stage_wasm`. `wasm_hash` is a topic so indexers can filter for a specific
hash. The slot is advisory — `upgrade` will reject a hash that differs from the
staged one, but will proceed if nothing is staged.

| Test | What it checks |
|------|----------------|
| `test_wasm_staged_event_shape` | Full event list matches: topic symbol `"wasm_staged_event"`, `wasm_hash` topic, `staged_by` and `timestamp` in data |

### StagedWasmClearedEvent (Issue #300)

```
topics: ["staged_wasm_cleared_event", wasm_hash]
data:   { cleared_by, timestamp }
```

Emitted when the staged WASM slot is cleared via `clear_staged` before the
upgrade is executed. Only emitted when something was actually staged; a no-op
clear produces no event.

| Test | What it checks |
|------|----------------|
| `test_staged_wasm_cleared_event_shape` | Full event list matches: topic symbol, `wasm_hash` topic, `cleared_by` and `timestamp` in data |

---

### UpgradeProposedEvent (Issue #301)

```
topics: ["upgrade_proposed_event", proposal_id]
data:   { wasm_hash, proposed_by, executable_at, timestamp }
```

Emitted when `propose_multisig_upgrade` creates a new upgrade proposal.
`proposal_id` is the monotonic `u32` counter assigned to this proposal.
`executable_at` is the earliest ledger timestamp at which `execute_upgrade`
may succeed (= `timestamp + delay_secs`).

| Test | What it checks |
|------|----------------|
| `test_upgrade_proposed_event_shape` | One event emitted; topic symbol `"upgrade_proposed_event"`; `proposal_id` topic is `0` for the first proposal |

### UpgradeApprovedEvent (Issue #301)

```
topics: ["upgrade_approved_event", proposal_id]
data:   { approved_by, approval_count, timestamp }
```

Emitted each time an eligible signer calls `approve_upgrade`. `approval_count`
is the running total of distinct approvals after this one is recorded.
Subscribers can watch `approval_count` to know when the threshold will be met
without reading contract state.

| Test | What it checks |
|------|----------------|
| `test_upgrade_approved_event_shape` | One event emitted; topic symbol `"upgrade_approved_event"`; `proposal_id` topic matches |

### UpgradeProposalExecutedEvent (Issue #301)

```
topics: ["upgrade_proposal_executed_event", proposal_id]
data:   { wasm_hash, executed_by, approval_count, timestamp }
```

Emitted when `execute_upgrade` successfully swaps the contract WASM. Always
followed immediately by `UpgradedEvent` in the same invocation. `approval_count`
is the total number of distinct approvals the proposal accumulated.

### UpgradeProposalCancelledEvent (Issue #301)

```
topics: ["upgrade_proposal_cancelled_event", proposal_id]
data:   { wasm_hash, cancelled_by, timestamp }
```

Emitted when the admin discards a live proposal via `cancel_upgrade_proposal`
before execution.

| Test | What it checks |
|------|----------------|
| `test_upgrade_proposal_cancelled_event_shape` | One event emitted; topic symbol `"upgrade_proposal_cancelled_event"`; `proposal_id` topic matches |

---

### `version() -> (u32, u32, u32)`

Returns the deployed contract version as `(major, minor, patch)`.

| | |
|---|---|
| **Auth** | None |
| **Mutates** | No |

The version is written to instance storage by `initialize`. Instances deployed
before version tracking existed carry no stored version and report the build
constant `1.1.0` instead.

Fresh instances initialize at `1.1.0`. An already-initialized `1.0.0` instance
retains its stored version after a WASM upgrade; the admin must call
`migrate([1, 1, 0])` after installing the version that includes `batch_verify`.

```bash
stellar contract invoke --id $ID --source deployer --network testnet \
  -- version
```

#### Tuple vs. String Formatting

On-chain storage and ABI entrypoints (`version()`, `get_version()`, `migrate()`)
use the `(u32, u32, u32)` tuple (rendered as `[1, 1, 0]` by `stellar contract invoke`).
For CLI operator logs and upgrade diagnostics, `src/version.rs` provides `Display`
implementations:

- `Version`: `"<major>.<minor>.<patch>"` (e.g. `"1.1.0"`).
- `MigrationState`: `"not_required"`, `"pending"`, `"in_progress"`, `"completed"`, `"failed"`.
- `CompatibilityInfo`: `"current=<v> target=<v> migration_required=<bool> breaking_changes=<bool> data_migration_required=<bool>"`.

---

### `is_compatible(major: u32, minor: u32, patch: u32) -> bool`

Reports whether the deployed contract satisfies a client's minimum required
version.

| | |
|---|---|
| **Auth** | None |
| **Mutates** | No |

Rules:

- A higher major version is always compatible with a lower required major
- Within the same major, the deployed minor and patch must be at least the
  required ones
- A lower deployed version than required returns `false`

```bash
stellar contract invoke --id $ID --source deployer --network testnet \
  -- is_compatible --major 1 --minor 0 --patch 0
```

---

## Admin Transfer Functions (Issue #195)

### `propose_admin_transfer(new_admin: Address, delay_seconds: u64) -> Result<(), ContractError>`

Proposes a transfer of admin rights to `new_admin` with a mandatory delay.

| | |
|---|---|
| **Auth** | Contract admin |
| **Mutates** | Yes |
| **Errors** | `NotInitialized`, `Paused`, `NotAuthorized`, `ZeroAddress` |
| **Events** | `AdminTransferProposedEvent` |

A second call while a proposal is pending **overwrites** it (correcting address or delay is allowed during the window). The current admin remains the only admin throughout.

### `cancel_admin_transfer() -> Result<(), ContractError>`

Cancels a pending admin transfer proposal. No-op if no proposal is pending.

| | |
|---|---|
| **Auth** | Contract admin |
| **Mutates** | Yes |
| **Errors** | `NotInitialized`, `NotAuthorized` |
| **Events** | `AdminTransferCancelledEvent` |

### `execute_admin_transfer(caller: Address) -> Result<(), ContractError>`

Accepts the pending transfer. Must be called by the proposed new admin after the delay elapses.

| | |
|---|---|
| **Auth** | `caller` must be the proposed new admin |
| **Mutates** | Yes — atomically rotates `ADMIN_KEY`, removes old admin's `Role::Admin`, grants `Role::Admin` to the new admin |
| **Errors** | `NotInitialized`, `Paused`, `NoPendingAdminTransfer`, `NotAuthorized`, `AdminTransferDelayActive` |
| **Events** | `AdminTransferExecutedEvent` |

### `get_admin_transfer() -> Option<AdminTransferProposal>`

Returns the pending admin transfer proposal, or `None` if no transfer is pending.

| | |
|---|---|
| **Auth** | None |
| **Mutates** | No |

```rust
struct AdminTransferProposal {
    new_admin: Address,
    proposed_by: Address,
    proposed_at: u64,
    executable_at: u64,
}
```

---

## Pending Re-verification Functions (Issues #208, #587)

### Pending re-verification flags (storage behavior)

The internal storage flag records whether a username requires re-verification.

The flag is set automatically when a verified user re-registers to a different
Stellar address, invalidating their prior verification. It is cleared once
the record is `verify`'d again. Returns `false` for unknown usernames and
removed users. Works while the contract is paused.

The ABI has **one** pending-reverify read:
[`get_pending_reverify(offset: u32, limit: u32)`](#get_pending_reverifyoffset-u32-limit-u32---resultvecstring-contracterror),
which delegates to `crate::storage::get_pending_reverify_page` (internal-only,
not exported on the contract ABI). There is no `get_pending_reverify(github_username) -> bool`
contract endpoint. The contract does export a separate, clamping
`get_pending_reverify_page(offset, limit)` entry point (Issue #208) whose
`limit` is capped at `MAX_PAGE_LIMIT` instead of rejected; its semantics are
documented in [DASHBOARD_SYNC.md](DASHBOARD_SYNC.md#clamping-variant-get_pending_reverify_page-issues-208-1077).
Check a single name by scanning the paginated username list or use `get_address` /
`get_record_proof`; the response contains usernames only, never Stellar addresses
or other sensitive data.

| | |
|---|---|
| **Exported entrypoint** | `get_pending_reverify(offset: u32, limit: u32) -> Result<Vec<String>, ContractError>` |
| **Auth** | None (public read, no admin credentials) |
| **Mutates** | No |
| **Works while paused** | Yes |
| **Errors** | `NotInitialized` (code `2`), `InvalidBatchSize` (code `14`), `NetworkMismatch` (code `30`) |
| **Events** | None emitted on flag set/clear (poll `get_pending_reverify`) |

The public scan endpoint is `get_pending_reverify(offset, limit)`, documented
above. The internal per-name flag lookup and page helper are not separate ABI
entrypoints.

**Dashboard sync note:** Poll this endpoint to discover which contributors need
a fresh off-chain GitHub identity check after an address change. See
[DASHBOARD_SYNC.md § Pending Re-verification](DASHBOARD_SYNC.md#pending-re-verification-issue-208).

**Dashboard sync note:** Poll `get_pending_reverify` to discover which contributors
need a fresh off-chain GitHub identity check after an address change. Because the
list is public, dashboards must follow the redaction policy in
[SECURITY.md § Public pending re-verification listings](SECURITY.md#public-pending-re-verification-listings-issue-860).
See also [Error codes & integrator notes](#error-codes--integrator-notes-for-get_pending_reverify),
[EVENT_INDEXING.md § Pending Re-verification Signals and Poll API](EVENT_INDEXING.md#pending-re-verification-signals-and-poll-api),
and [DASHBOARD_SYNC.md § Pending Re-verification](DASHBOARD_SYNC.md#pending-re-verification-issue-208).
Consumer flow, sparse-page loop, event hooks, and failure codes:
[DASHBOARD_SYNC.md § Consumer flow for pending reverify pages](DASHBOARD_SYNC.md#consumer-flow-for-pending-reverify-pages-issue-866).

---

## Attestation-Required Config (Issue #198)

### `set_attestation_required(caller: Address, required: bool) -> Result<(), ContractError>`

Configures whether a published attestation is mandatory before `upgrade` and
multisig `execute_upgrade`.

When `required = true`, `upgrade` fails with `AttestationRequired` (code 29)
if no valid attestation is published. When `required = false` (default),
unattested upgrades are allowed and provenance notes them as such.

When `required = true`, the upgrade paths fail with `AttestationRequired`
(code 29) if no attestation record is present. `upgrade` additionally checks
that the attestation hash matches and has not expired; multisig
`execute_upgrade` currently checks only that a record is present. When
`required = false` (default), unattested upgrades are allowed and provenance
notes them as such.

Honors the instance's recorded network tag (`require_matching_network`), failing
with `NetworkMismatch` (code 30) if invoked on a different network. Works while
the contract is paused.

`caller` must not be the well-known zero/burn address
(`GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF`): it is rejected
with `ZeroAddress` (code 16) before `require_auth`, even under
`mock_all_auths`, and leaves the stored flag unchanged.

| | |
|---|---|
| **Auth** | Contract admin |
| **Mutates** | Yes |
| **Errors** | `NotInitialized`, `ZeroAddress`, `NetworkMismatch`, `NotAuthorized` |

**Since:** added in Issue #198. Existing deployments default to `false`.

The policy may be changed while paused. Clearing a pending attestation does
not change the policy; disable it explicitly with `required = false`.

Enablement checklist for operators (see
[ADMIN_RUNBOOK § set_attestation_required](ADMIN_RUNBOOK.md#set_attestation_required--require-pre-declared-hashes)):
stage the WASM hash and attest it first, monitor upgrade reason codes during
the window, and disable with `required = false` (or re-attest) if the hash or
expiry is wrong. Do not enable mid-Wave without a live attestation.

### `get_attestation_required() -> bool`

Returns whether WASM attestation is required before `upgrade` and multisig
`execute_upgrade`. Defaults to `false`. This is the canonical getter.

| | |
|---|---|
| **Auth** | None |
| **Mutates** | No |

**Deprecated alias decision (Issue #972):** `is_attestation_required()` remains
callable for backward compatibility as a deprecated alias of
`get_attestation_required()` and returns the exact same stored flag. It is not a
separate ABI surface; new integrations, dashboards, and operator tooling must
use `get_attestation_required()`.

Pair this read with `get_health().attestation_present`: that field only reports
whether an attestation is currently live, not whether it is required. The
`required=true` / `attestation_present=false` divergence is fail-closed on
upgrade (`AttestationRequired`, code 20; `AttestationExpired`, code 12 for a
stale hash) and its alert mapping is in
[CONTRACT_HEALTH.md § Attestation divergence alert mapping](CONTRACT_HEALTH.md#attestation-divergence-alert-mapping-issue-848).

---

## batch_remove Return Value (Issue #205)

`batch_remove` returns `BatchSummary` (was previously `void` in the ABI
documentation). Clients that ignored the return value continue to work
without any changes. New clients should use the returned summary to
determine partial-success outcomes without scanning events.

```rust
struct BatchSummary {
    total: u32,       // total items attempted
    successful: u32,  // items removed
    failed: u32,      // items skipped (not registered, etc.)
    success_rate: u32 // integer percentage (0–100)
}
```

`all_successful()` is `true` only for a non-empty batch with `failed == 0`;
`any_successful()` is `true` only when at least one item succeeded (both are
`false` for an empty summary). Empty batch requests are rejected with
`InvalidBatchSize` before this summary is constructed.

**Since:** Issue #205. The function signature in the WASM ABI changed from
`() -> void` to `() -> BatchSummary`. Clients compiled against the old
bindings should regenerate via `make bindings`.

---

## Dry-run repair report

Issue #811 pins this report shape for dashboard parsers.
`scripts/validate_registry.sh` is read-only — it never proposes or applies
writes. With `REPORT_FILE` set it additionally emits a JSON **dry-run repair
report** whose field names and order are a v1 compatibility surface for
dashboard parsers. Any change to the keys, nesting, or ordering below is an
ABI-level change and must bump `schema_version`.

```bash
CONTRACT_ID=C... REPORT_FILE=repair-report.json \
  ./scripts/validate_registry.sh registry-export-testnet.json
```

```json
{
  "schema_version": 1,
  "tool": "validate_registry",
  "contract_id": "C...",
  "network": "testnet",
  "generated_at": "2026-01-01T00:00:00Z",
  "export": {
    "exported_at": "2026-01-01T00:00:00Z",
    "total": 42,
    "verified": 17
  },
  "counters": {
    "onchain_total": 42,
    "onchain_verified": 17,
    "parity": true
  },
  "mismatches": {
    "missing_onchain": 0,
    "address_mismatch": 0,
    "verified_mismatch": 0,
    "missing_from_export": 0,
    "total": 0
  },
  "admin_diff_enabled": true,
  "result": "ok"
}
```

| Field | Type | Semantics |
|-------|------|-----------|
| `schema_version` | `u32` | `1` for this shape; bump on any field rename/removal/reorder |
| `tool`, `contract_id`, `network` | string | Provenance of the report |
| `generated_at` | string | Report time, ISO-8601 UTC; `exported_at` is the source export's timestamp (empty string if absent) |
| `export.total`, `export.verified` | `u32` | Counts derived from the export file |
| `counters.onchain_total`, `counters.onchain_verified` | `u32` or `null` | Live `get_stats()` values; `null` if that read failed |
| `counters.parity` | `bool` or `null` | Both `get_stats()` counters equal the export counts; `null` when unavailable |
| `mismatches.*` | `u32` | Per-category counts matching the `MISSING_ONCHAIN`, `ADDRESS_MISMATCH`, `VERIFIED_MISMATCH`, `MISSING_FROM_EXPORT` lines; `total` is their sum |
| `admin_diff_enabled` | `bool` | Whether `ADMIN_SOURCE` was supplied (the `missing_from_export` check only runs then) |
| `result` | `"ok"` \| `"mismatch"` | `"mismatch"` if any mismatch count is non-zero or counter parity is `false` |

The report never causes a state change: the script's exit status remains
`0` (match), `1` (mismatch), or `2` (usage/config error), independent of
`REPORT_FILE`. See [CONTRACT_HEALTH.md](CONTRACT_HEALTH.md#dry-run-repair-report)
for operator interpretation of a failing report.

---

## TypeScript Bindings

The Stellar CLI generates a typed client package straight from the deployed
WASM, so the bindings never drift from the contract that produced them.

```bash
make bindings CONTRACT_ID=$CONTRACT_ID NETWORK=testnet
make bindings-build CONTRACT_ID=$CONTRACT_ID NETWORK=testnet   # also installs and compiles
```

| Variable | Default | Purpose |
|----------|---------|---------|
| `CONTRACT_ID` | *(required)* | Deployed contract to read the ABI from |
| `NETWORK` | `testnet` | Network the contract lives on |
| `BINDINGS_DIR` | `bindings/typescript` | Output directory for the generated package |
| `PKG_MANAGER` | `pnpm` | Package manager used by `bindings-build` |

The output directory is git-ignored. Generated bindings are a build artifact,
not source: regenerate them after every deploy rather than committing them.
CI generates bindings from the exact WASM artifact built in the quality job and
publishes them as the `trustbridge-typescript-bindings` workflow artifact for
14 days. On a pull request, download that artifact from the workflow run when
you need to consume the proposed ABI; do not copy generated files into the
repository.

For local generation from a release artifact, use the Makefile target without
requiring a deployed contract ID:

```bash
make bindings WASM=target/wasm32v1-none/release/trustbridge_contract.wasm
```

The existing `CONTRACT_ID` form remains available for generating from a
deployed contract:

```bash
make bindings CONTRACT_ID=$CONTRACT_ID NETWORK=testnet
```

### Version handshake

Call `is_compatible` once at client startup and fail fast when the deployed
contract is older than the bindings expect:

```ts
const client = new Client({ contractId, networkPassphrase, rpcUrl });

const { result: compatible } = await client.is_compatible({
  major: 1,
  minor: 0,
  patch: 0,
});

if (!compatible) {
  const { result: deployed } = await client.version();
  throw new Error(
    `trustbridge-contract ${deployed.join(".")} is older than this client requires`,
  );
}
```

Read-only calls simulate against RPC and never submit a transaction, so the
handshake costs no fees.

### Semver compatibility policy

`is_compatible(major, minor, patch)` treats its arguments as the minimum
version required by the caller. Compatibility is checked in semver order:

| Deployed version | Minimum requested | Result | Policy |
|---|---|---:|---|
| `1.0.0` | `1.0.0` | `true` | Exact version is compatible |
| `1.0.1` | `1.0.0` | `true` | Patch releases are compatible |
| `1.1.0` | `1.0.1` | `true` | Newer minor releases are compatible |
| `1.0.0` | `1.0.1` | `false` | Older patch releases are rejected |
| `1.0.9` | `1.1.0` | `false` | Older minor releases are rejected |
| `2.0.0` | `1.1.0` | `true` | A newer major is newer than the minimum gate |
| `1.1.0` | `2.0.0` | `false` | An older major is rejected |

The current feature gates are kept in sync with the table below. The unit
tests in `src/version.rs` fail if either constant drifts:

| Capability | Constant | Minimum version |
|---|---|---:|
| `batch_verify` | `BATCH_VERIFY_MIN_VERSION` | `1.1.0` |
| Cross-contract read surface | `CROSS_CONTRACT_READ_MIN_VERSION` | `1.0.0` |

Gate boundary behavior (`supports_batch_verify` /
`supports_cross_contract_reads`, pinned by unit tests in `src/version.rs`):

| Gate | Just below minimum | At minimum | Just above minimum |
|---|---:|---:|---:|
| `batch_verify` (`1.1.0`) | `1.0.9` → `false` | `1.1.0` → `true` | `1.1.1` / `1.2.0` → `true` |
| Cross-contract reads (`1.0.0`) | `0.9.9` → `false` | `1.0.0` → `true` | `1.0.1` / `1.1.0` → `true` |

Major-version incompatibility overrides minor/patch ordering: a deployed
version with a lower major returns `false` even if its minor/patch exceed the
gate (`0.99.99` fails both gates), while a higher major satisfies a lower-major
minimum at `x.0.0` (`2.0.0` passes both gates). Tests:
`batch_verify_gate_covers_just_below_at_and_above_minimum`,
`cross_contract_read_gate_covers_just_below_at_and_above_minimum`, and
`feature_gates_reject_major_version_incompatibility` in `src/version.rs`.

Compatibility is a version-order gate, not permission to make a breaking ABI
change without review. Any breaking change requires a major `CONTRACT_VERSION`
bump, an explicit migration story, and updated consumer minimums. Additive
features introduced after a published minimum use a minor bump and must add or
update their own minimum-version constant and policy-table case.

### Regeneration checklist

1. Bump `CONTRACT_VERSION` in `src/lib.rs`, `[package].version` in `Cargo.toml`,
   and the top versioned heading in `CHANGELOG.md` together. Parity is enforced
   by `cargo test --test version_parity` and `./scripts/check_version_parity.sh`
   (`make version-parity-check`).
2. Deploy, then run `make bindings CONTRACT_ID=...`.
3. Bump the minimum version in the consuming client's handshake.

A contract change that alters the ABI without a version bump leaves clients
unable to detect the drift, so the bump is a review blocker.

---

## Registration cooldown (Issue #4 / #296)

The per-username registration cooldown is **enforced by the contract itself** —
there is no helper an integrator has to remember to call.

- `set_cooldown(seconds)` (admin-only) configures the window; `0` disables it.
- On a **successful** mutation, `register`, `verify`, and the
  username/address-change paths stamp the username's last-action timestamp.
- While the window is open, a follow-up mutation on that username fails with
  `CooldownActive` (code 8). A username with no prior recorded action is never
  in cooldown, so first-time registration always succeeds immediately.
- `is_registration_in_cooldown(github_username) -> bool` is the **read-only**
  view of that state, for dashboards, the action runner, and cross-contract
  callers.

There is **no `record_action` entry point.** An earlier build exported a
public, unauthenticated `record_action(github_username)` that simply wrote the
current timestamp. Because it took no auth, any caller could push an arbitrary
username into cooldown and block its registration — a griefing vector — and it
was redundant once enforcement moved inline. It was removed in Issue #296. If
you called it, delete the call: the cooldown is applied automatically by the
mutating functions above.

---

## Cross-Contract Read Interface

Sibling TrustBridge contracts (payout, attestation, and future Waves) can
query registry state directly via Soroban's cross-contract call
(`env.invoke_contract`), instead of duplicating registration/verification
storage of their own. This section is the safe subset of the ABI for that use
case — no new functions were added for it, only a fence around which existing
ones are appropriate to call from another contract's execution context.

### Safe to call cross-contract

All of the following are read-only (no `.set`/`.remove` on storage) and
require **no authorization** beyond the standard `require_not_paused` guard
where noted, so a calling contract needs no signature from the registry's
admin or any registrant to invoke them:

| Function | Returns | Notes |
|---|---|---|
| `get_address(github_username)` | `Option<ContributorRecord>` | Core identity lookup |
| `has_record(github_username)` | `bool` | Cheap existence check, avoids decoding the full record |
| `get_record_proof(github_username)` | `RecordProof` | Existence proof for light clients: verified bit, storage key, TTL policy |
| `get_public_paginated(cursor, limit)` | `Result<ExportPage, ContractError>` | Paginated read; **available while the registry is paused** (Issue #294) — only `NotInitialized` can fail it |
| `get_stats()` | `Stats` | `{ total, verified, ever_verified }` |
| `get_verified_count()` | `u32` | Live count; drops on revoke |
| `get_ever_verified_count()` | `u32` | Monotonic; never drops |
| `get_role(address)` | `Option<Role>` | RBAC lookup, e.g. to gate a payout on `Role::Verifier` |
| `is_paused()` / `is_contract_paused()` | `bool` | Check before a call that would otherwise fail on `Paused` |
| `is_registration_in_cooldown(github_username)` | `bool` | |
| `version()` | `(u32, u32, u32)` | |
| `is_compatible(major, minor, patch)` | `bool` | Guard the same way a TypeScript client would (see version handshake above) |
| `max_username_len()`, `is_username_valid(github_username)`, `usernames_match(a, b)` | — | Pure validation helpers, no storage access at all |

`Version::supports_cross_contract_reads()` (`src/version.rs`) gates on this
surface the same way `supports_batch_verify()` gates on the batched
verification entry point, for a caller that wants to assert compatibility
before invoking.

### Not part of this surface: admin exports

`get_all_registered`, `get_registered_page`, and `get_registered_paginated`
call `admin.require_auth()` internally. A cross-contract invocation executes
in the *calling* contract's authorization context — it cannot supply the
registry admin's signature — so these calls will fail auth when invoked from
another contract, regardless of caller identity. Sibling contracts needing a
bulk export must go through the admin's own off-chain tooling, not a
cross-contract call. This is deliberate: the registry has no notion of a
"trusted contract" allowlist, so widening the export surface would mean any
deployed contract could exfiltrate the full registry, not just the intended
consumer.

This deny is covered by tests, not just this note:
`tests/integration.rs::cross_contract_caller_cannot_run_get_registered_paginated`,
`…_get_registered_page`, and `…_get_all_registered` assert a contract caller
fails auth on every admin export, while
`cross_contract_public_read_surface_is_reachable` confirms the read surface
above stays callable. See also `docs/SECURITY.md` §
*Cross-Contract Callers and Admin Exports*.

### Example: a hypothetical payout contract reading verification status

```rust
// From within another contract's implementation:
let registry_id: Address = /* stored sibling contract ID */;
let verified: Option<ContributorRecord> = env.invoke_contract(
    &registry_id,
    &Symbol::new(&env, "get_address"),
    (github_username,).into_val(&env),
);
```

No storage migration is required to adopt this: every function above already
exists in the deployed 1.0.0 ABI, so a v0.1 consumer contract can start
reading today without waiting on a TrustBridge registry upgrade.

---

## Cost and Benchmarks

Every state-changing call consumes ledger CPU instructions and memory. The
benchmark suite lives with the unit tests in `src/lib.rs` under the
`// === Cost benchmarks` section and reports metered cost per operation using
`env.cost_estimate().budget()`.

```bash
make bench              # print CPU/memory cost for every benchmarked operation
make bench-export       # export-only run, results written to bench-results.txt
make bench-max-username # register at the max-length username, written to bench-max-username-register.txt
```

Output is CSV so it can be diffed between branches:

```
operation,size,cpu_instructions,memory_bytes
get_all_registered,1,...,...
get_all_registered,10,...,...
get_all_registered,50,...,...
get_all_registered,100,...,...
```

### What is benchmarked

| Benchmark | Covers |
|-----------|--------|
| `test_bench_export_cpu_cost` | `get_all_registered` at registry sizes 10, 20, 40, 80 |
| `test_bench_username_case_normalization` | `usernames_match` at 10, 50, 100, 200 comparisons (`make bench-username`) |
| `test_bench_core_operation_cpu_cost` | `register`, `get_address`, `get_stats` |
| `test_bench_double_verify_rejection` | Rejected double-verify (`AlreadyVerified`) versus accepted `verify` (Issue #58) |
| `test_bench_failure_path_costs_less_than_success` | Rejected `verify` versus accepted `verify` |
| `test_bench_max_length_username_register` | `register` at a 1-character username versus the maximum accepted length (`MAX_USERNAME_LEN`, currently 39 — read `max_username_len()` rather than hardcoding it) (`make bench-max-username`, Issue #91) |

### Regression guards

Absolute instruction counts shift between `soroban-sdk` releases, so the suite
asserts on shape rather than fixed numbers:

- Export cost is **monotonic** in registry size. A drop means the export stopped
  visiting every record.
- Export cost at the largest size stays within **3x the size ratio** of the
  smallest-size baseline. This passes for a linear scan and fails for quadratic
  growth.
- Username case normalization is **monotonic** in comparison count and obeys the
  same 3x linearity ceiling. Normalization runs on a fixed stack buffer, so a
  regression that introduces per-comparison allocation or a nested scan fails
  here.
- A rejected call costs **strictly less** than the equivalent accepted call, so
  a missing-username lookup cannot become a cheap way to burn ledger budget.
- The max-length username register costs **at least as much** as a
  1-character register, and no more than **5x** that baseline. `register`'s
  extra work for a longer username is a fixed-size copy into the 39-byte
  validation buffer, not a nested or per-character scan, so a wide gap over
  the baseline signals a complexity regression rather than expected growth.
  Since `MAX_USERNAME_LEN` (39) is pinned by an assertion in
  `test_bench_max_length_username_register`, an incompatible change to the
  username length policy fails the benchmark outright instead of silently
  benchmarking a username that no longer represents the worst case.

### Max-length username register — expected range (Issue #91)

`make bench-max-username` prints one CSV line for a 1-character register and
one for a 39-character (`MAX_USERNAME_LEN`) register. As with the other
benchmarks, absolute instruction counts drift between `soroban-sdk` releases —
what matters is the **ratio** between the two lines, which the test enforces
must stay within 5x. Re-run after any change to `register`, `is_valid_github_username`,
or the storage/index write path, and compare the new ratio against the
previous CSV output committed alongside the change (or against
`bench-max-username-register.txt` from the prior run) to catch a regression
before it reaches testnet.

### Caveats

- Benchmarks run in the native test host, not in WASM. Numbers are useful for
  comparing branches and spotting complexity regressions, not for predicting
  exact mainnet fees. Use `stellar contract invoke` against testnet for fee
  estimates.
- The measured section resets the budget to unlimited. This keeps cost tracking
  on while removing the ledger ceiling that a 100-entry export would otherwise
  trip mid-measurement.
- `get_all_registered` reads one ledger entry per record, and Soroban rejects an
  invocation whose footprint exceeds **100 ledger entries**. The export
  benchmark therefore tops out below that ceiling; past roughly 100
  contributors, `get_registered_page` / `get_registered_paginated` is the only
  workable export path.
- `get_all_registered` is admin-only and scans the full index. At large
  contributor counts, prefer event indexing (see
  [EVENT_INDEXING.md](EVENT_INDEXING.md)) over repeated full exports.

### Simulate-register gas reporting

In addition to the in-process benchmark suite, operators can simulate real network
resource consumption using `stellar contract invoke` **without** submitting a transaction
or spending funds.  This is the recommended way to set Wave invoke budgets.

```bash
make simulate-register CONTRACT_ID=$CONTRACT_ID STELLAR_ADDR=$STELLAR_ADDR
# or directly:
stellar contract invoke \
  --id $CONTRACT_ID \
  --source-account deployer \
  --network testnet \
  -- register \
  --github-username octocat \
  --stellar-address $STELLAR_ADDR
```

Omitting `--send=yes` triggers simulation mode.  The CLI prints resource fields
including `cpu_instructions`, `mem_bytes`, and `min_resource_fee` (in stroops).

Compare baseline (short username) vs. max-length (39 chars) to see the
username-length delta (Issue #111 — `#77` cross-reference):

```bash
make simulate-register-compare CONTRACT_ID=$CONTRACT_ID STELLAR_ADDR=$STELLAR_ADDR
# Writes both results to simulate-register-results.txt for diffing
```

**Limitations:** simulation fees are approximations — actual fees may differ under
ledger load, after protocol upgrades, or if the simulated footprint differs from the
live footprint.  See [DEPLOYMENT.md#simulate-register-gas-reporting](DEPLOYMENT.md#simulate-register-gas-reporting)
for a full field-by-field interpretation guide and caveats.

---

## GDPR Privacy & Right to Erasure Hook

For GDPR compliance, the contract maps only technical identifiers: a GitHub username string, a Stellar public address, a registration timestamp, and a verification status boolean. 

### Data Inventory
The contract stores no personal identifiable information (PII) like names, email addresses, or phone numbers. All data relating to a user is contained in the `ContributorRecord` struct:
- `stellar_address: Address`
- `registered_at: u32`
- `verified: bool`

### Requesting Export
A user can export their on-chain registry data by invoking `get_address` (publicly available). Admins can export all registrations via `get_all_registered` or page-by-page via `get_registered_paginated`.

### Erasing Data
To fulfill a GDPR "Right to Erasure" request, a user or admin should call the `remove` function. Calling `remove` deletes the user's `ContributorRecord` entry from persistent storage and cleans up the index reference, deleting all trace of the mapping on the active ledger state.

---

## CLI Tips

- Use `--` to separate Stellar CLI flags from contract arguments
- Read-only functions simulate locally — no `--send` needed
- State-changing functions require `--send=yes`
- Run `stellar contract invoke --id $ID -- --help` for auto-generated help from the WASM schema

See also: [Stellar CLI invoke argument types](https://developers.stellar.org/docs/tools/cli/cookbook/contract-invoke-arguments)

---

## New Functions (Issues #207, #210, #212, #214)

### `get_health() -> Result<HealthSnapshot, ContractError>` (Issue #210)

Returns a packed health snapshot for dashboards and CI probes.

| | |
|---|---|
| **Auth** | None |
| **Mutates** | No |
| **Works while paused** | ✅ |
| **Errors** | `NotInitialized`, `NetworkMismatch` |

See [CONTRACT_HEALTH.md](CONTRACT_HEALTH.md) for full reference, and
[Choosing a probe & alert SLOs](CONTRACT_HEALTH.md#choosing-a-probe--alert-slos-issue-756)
for when to prefer `get_health_probes`. `NotInitialized` is the only contract
error, so any other failure is RPC or transport.

### `get_health_probes() -> Result<HealthSnapshot, ContractError>`

Post-init smoke alias of `get_health()`. Returns the identical `HealthSnapshot`
struct with the same read-only, pause-exempt, and network-tag semantics. Used by
`scripts/futurenet_smoke_test.sh` and `make invoke-health-probes`.

| | |
|---|---|
| **Auth** | None |
| **Mutates** | No |
| **Works while paused** | ✅ |
| **Errors** | `NotInitialized`, `NetworkMismatch` |

---

### `migrate(new_version: (u32, u32, u32)) -> Result<(), ContractError>` (Issue #207)

Advances the schema version and runs applicable data-migration steps.

New in this release: `migrate` now executes registered migration steps, not
just a version bump. The registered step for `v1.0.0 → v1.1.0` rewrites every
`ContributorRecord` to normalise the `registered_at` field layout. Calling
`migrate` twice with the same target version returns `InvalidVersion` (idempotent).

| | |
|---|---|
| **Auth** | Admin |
| **Mutates** | Yes |
| **Errors** | `NotInitialized`, `Paused`, `NotAuthorized`, `InvalidVersion` |

---

### Challenge-period functions (Issue #214)

#### `start_challenge(caller: Address, github_username: String) -> Result<(), ContractError>`

Starts a challenge on a registered username. Locks the name for
`DEFAULT_CHALLENGE_DELAY_SECS` (48 h). Re-registration is blocked while the
challenge is active. Emits `ChallengeStartedEvent`.

| | |
|---|---|
| **Auth** | Admin |
| **Errors** | `NotInitialized`, `Paused`, `NotAuthorized`, `NotRegistered`, `ChallengeAlreadyActive` |

**Challenge lifecycle and replay protection:**

- Each challenge is stored per-username, not by a separate ID
- **Challenges are single-use**: Once `complete_challenge` or `cancel_challenge`
  consumes a challenge, that challenge is permanently removed and cannot be
  replayed
- Attempting to `complete_challenge` on an already-completed challenge returns
  `NoChallengeActive`, not a fresh removal
- Attempting to `cancel_challenge` on an already-cancelled challenge returns
  `NoChallengeActive`, not an idempotent success
- If a username is **re-registered** after a challenge completes (removes the
  record), a new `start_challenge` on that re-registered username creates a
  **fresh, independent challenge** with its own lifecycle and timestamps

**Challenge removal clears the challenge atomically:**
- `complete_challenge` removes both the registration record and the challenge
- `cancel_challenge` removes only the challenge; the registration remains
- Self-remove (`remove` called by the registrant) during an active challenge
  clears **both** the record and the challenge
- In all cases, once a challenge is consumed, it cannot be reused. The
  protection is structural: the challenge record is deleted, so subsequent
  `complete_challenge` or `cancel_challenge` calls fail with `NoChallengeActive`
  before attempting any state mutation

**Pending re-verification interaction:** A verified address change sets the
pending-reverify flag and clears verification. Starting or cancelling a
challenge does not change that flag: cancellation preserves it because the
registration remains. Completing a challenge removes the registration and
clears its pending-reverify flag, so the username no longer appears in
`get_pending_reverify`. This is covered by
`tests/challenge.rs::test_cancel_challenge_preserves_pending_reverify_after_address_change`
and `tests/challenge.rs::test_complete_challenge_clears_pending_reverify_after_address_change`.

Covered by `tests/challenge.rs`: `test_consumed_challenge_cannot_be_reused_via_complete`,
`test_consumed_challenge_cannot_be_reused_via_cancel`,
`test_new_challenge_on_re_registered_username_is_independent`, and
`test_self_remove_during_challenge_clears_challenge`.

#### `cancel_challenge(caller: Address, github_username: String) -> Result<(), ContractError>`

Cancels a pending challenge, restoring normal registration behaviour.
Emits `ChallengeCancelledEvent`.

| | |
|---|---|
| **Auth** | Admin |
| **Errors** | `NotInitialized`, `Paused`, `NotAuthorized`, `NoChallengeActive` |

**Idempotency:** `cancel_challenge` is **not** idempotent. The first call succeeds
and removes the challenge; a second call on the same username returns
`NoChallengeActive`. This prevents silent double-cancel logic bugs and ensures
operators know when they're canceling a challenge that no longer exists.

#### `complete_challenge(caller: Address, github_username: String) -> Result<(), ContractError>`

Completes a challenge after the delay has elapsed, removing the registration.
Emits `RemovedEvent` and `ChallengeCompletedEvent`.
The deadline is inclusive: completion returns `ChallengeNotResolvable` while
`timestamp < resolve_after` and is allowed at `timestamp == resolve_after`.

| | |
|---|---|
| **Auth** | Admin |
| **Errors** | `NotInitialized`, `Paused`, `NotAuthorized`, `NoChallengeActive`, `ChallengeNotResolvable`, `NotRegistered` |

**Idempotency:** `complete_challenge` is **not** idempotent. The first successful
call removes both the registration and the challenge; a second call returns
`NoChallengeActive`. Operators relying on idempotent retry logic should check
`get_challenge` before retrying a failed completion.

#### `get_challenge(github_username: String) -> Option<ChallengeRecord>`

Returns the active challenge record, or `None`.

| | |
|---|---|
| **Auth** | None |
| **Mutates** | No |

Returns `None` for usernames that:
- Never had a challenge
- Had a challenge that was completed (`complete_challenge` consumed it)
- Had a challenge that was cancelled (`cancel_challenge` consumed it)
- Had a challenge that was cleared by self-remove (`remove` called by registrant)
- Were re-registered after challenge completion (old challenge is gone; new challenge
  only appears after `start_challenge` is called again)

---

## Role enumeration (Issue #228)

### `get_role_holders(offset: u32, limit: u32) -> Vec<RoleHolder>`

Read-only; no auth. One page of `(address, role)` pairs, ordered by grant time
(oldest first).

- `limit` is capped at `MAX_ROLE_PAGE_LIMIT` (50). `0` or any larger value
  yields the cap — unlike the registry export entrypoints, this `0` does
  **not** mean `DEFAULT_PAGE_LIMIT` (20).
- An `offset` past the end returns an empty page rather than an error.
- **The admin is included** — `initialize` grants `Role::Admin` through the same
  path that maintains the index.
- Revoking a role compacts the index, shifting later entries down one. A caller
  paging with a stored offset should restart if `get_role_holder_count()`
  changed mid-walk.

### `get_role_holder_count() -> u32`

Read-only; no auth. Number of addresses currently holding a role. Lets a caller
size its pagination loop, and gives a dashboard a cheap drift check.

## Network tagging (Issue #231)

### `get_network_tag() -> Option<BytesN<32>>`

Read-only; no auth. The `network_id` recorded at `initialize`, or `None` for an
instance initialized before network tagging existed.

### `adopt_network_tag() -> Result<(), ContractError>`

Admin-only. Tags an untagged instance with the network it is running on, for
instances deployed before this field existed.

Deliberately **not** a re-tagging entry point: if a tag is already present and
disagrees with the live network, this returns `NetworkMismatch` (code 30) rather
than overwriting it. An entry point that could rewrite the tag would defeat the
check entirely. Re-adopting the *same* network is a no-op and succeeds, so a
migration script can call it unconditionally.

### Enforcement

`require_initialized` — which every gated entry point already calls — now also
compares the recorded network id against `env.ledger().network_id()`. A
mismatch returns `NetworkMismatch` (code 30) from **every** gated function,
read or write.

An instance with no recorded tag is allowed through, so contracts deployed
before this change keep working. Once a tag is present it is compared on every
call and never rewritten.

## New Functions (Issues #218, #219, #221, #223)

### Role expiry (Issue #221)

#### `set_role_with_expiry(target: Address, role: Role, expires_at: Option<u64>) -> Result<(), ContractError>`

Admin-only. Identical to `set_role`, except the grant lapses once
`env.ledger().timestamp() >= expires_at`. `None` behaves exactly like
`set_role` (no expiry). See the **Optional expiry** note under the `Role`
type above for the full semantics, including that expiry is lazy and never
affects the contract admin's own identity.

Emits `RoleGrantedEvent` (unchanged shape — expiry is not carried on the
event; read it back with `get_role_expiry`).

While a `set_role_delay` timelock is armed it cannot mint a role instantly:
it returns `RoleGrantNotReady` (35) unless `target` already actively holds
`role`, in which case only the expiry changes (e.g. to off-board a key
early). New grants go through `set_role` + `activate_role` (Issue #220).

#### `get_role_expiry(address: Address) -> Option<u64>`

Read-only; no auth. The raw expiry timestamp for `address`'s current role
grant — `None` for a no-expiry grant or no role at all. Unlike `get_role`,
this does not hide an already-past timestamp, so an operator can distinguish
"never expires" from "expired at T" without waiting for `remove_role`.

#### `has_role(address: Address, role: Role) -> bool`

Read-only; no auth. `true` iff `get_role(address) == Some(role)`.

### Time-bounded verification (Issue #218)

`config_verification`'s `expires_in` (seconds) is now enforced. `verify` and
`batch_verify` record a verification timestamp; expiry is checked against it.

#### `is_verification_active(github_username: String) -> bool`

Read-only; no auth; works while paused. The effective, expiry-aware status:
`true` only if the username is registered, `verified`, and — when
verification was configured with a non-zero `expires_in` — that window has
not lapsed. This differs from `get_address(..).verified` exactly when a
verification is raw-`true` but expired: the raw flag stays `true` (expiry is
lazy — see below), this reads `false`.

#### `get_verification_expiry(github_username: String) -> Option<u64>`

Read-only; no auth. The ledger timestamp the username's current verification
will expire at, or `None` if it cannot expire (never verified, verification
not configured, `expires_in == 0`, or revoked).

**Lazy expiry, and what it means for `verify` / `revoke_verification` /
`get_stats`:**

- `ContributorRecord.verified` is **not** flipped back to `false` in storage
  when the window lapses — only `revoke_verification` does that. Reads that
  need the effective status call `is_verification_active`, not the raw flag.
- `verify` on an expired-but-not-revoked username **renews** it (fresh
  timestamp) instead of returning `AlreadyVerified` — a verification that is
  still active is unaffected and still rejects a duplicate call.
- `revoke_verification` is unaffected by expiry: it acts on the raw
  `verified` flag regardless of whether it has also expired, and clears the
  verification timestamp either way.
- **Stats definition:** `get_stats().verified` / `get_verified_count()` count
  the raw `verified` flag, the same as before this issue — they do **not**
  subtract expired-but-unrevoked verifications. This keeps the counter an
  O(1) read instead of a full-registry scan on every call. Use
  `is_verification_active` for the per-record effective answer; there is no
  aggregate "currently active" counter.

### Signed export attestation (Issue #223)

#### `export_attestation(cursor: Option<BytesN<8>>, limit: u32) -> Result<ExportAttestation, ContractError>`

Admin-only; unaffected by the normal pause flag (same as
`get_registered_paginated` / `get_all_registered` — admin export tooling
stays available during maintenance). Pending re-verification flags do not
gate it either (Issue #864). Wraps the same page
`get_registered_paginated(cursor, limit)` would return with a SHA-256 digest,
the contract's schema version, and the ledger sequence — see the
`ExportAttestation` type above and
[ADMIN_RUNBOOK.md](./ADMIN_RUNBOOK.md#signed-export-attestation-issue-223)
for the offline verification workflow. An empty registry produces an empty
page and a real (deterministic) digest over it, not an error.

### Dual-control `batch_remove` (Issue #219)

#### `set_batch_remove_threshold(threshold: u32) -> Result<(), ContractError>`

Admin-only. `0` (default) disables dual control — `batch_remove` always
executes directly, exactly as before this issue. A non-zero value requires
any batch **larger** than it (strictly greater — a batch exactly at the
threshold is unaffected) to go through `propose_batch_remove` /
`execute_batch_remove` instead. A proposal is accepted only while no live
proposal exists; a proposal that has reached `BATCH_REMOVE_PROPOSAL_TTL_SECS`
is replaced by the new one.

#### `get_batch_remove_threshold() -> u32`

Read-only; no auth.

#### `propose_batch_remove(caller: Address, usernames: Vec<String>) -> Result<(), ContractError>`

Admin-only. Records the batch and proposer for later execution by a
*different* admin-equivalent address. Only one proposal may be pending;
returns `BatchRemoveProposalPending` if one already is (unless it has
expired — see below). Emits `BatchRemoveProposedEvent`.

#### `execute_batch_remove(caller: Address) -> Result<BatchSummary, ContractError>`

`caller` must be the contract admin or hold `Role::Admin`, **and** must not
be the address that proposed the batch — this is what makes it dual
control. Performs the removals with the same partial-success semantics as
`batch_remove`. A proposal at or past `BATCH_REMOVE_PROPOSAL_TTL_SECS`
(24 h, `86_400` seconds) is treated as gone (`NoPendingBatchRemove`) rather
than executed: the check is `now >= proposed_at + TTL`, so the exact boundary
is already expired. The stale slot is cleared on that execute attempt and a
fresh proposal can be made immediately. Emits `BatchRemoveExecutedEvent` plus
one `RemovedEvent` per removed username.

#### `cancel_batch_remove(caller: Address) -> Result<(), ContractError>`

Admin-only. Discards the pending proposal without executing it. Available
even while paused — see
[SECURITY.md](./SECURITY.md#dual-control-batch_remove-issue-219). Emits
`BatchRemoveCancelledEvent`.

#### `get_pending_batch_remove() -> Option<PendingBatchRemove>`

Read-only; no auth; works while paused.

Reverify flags do not alter the requested batch size or authorization checks.
A successful removal clears the removed registration's pending reverify flag;
flags on other registrations remain unchanged. Rejected authorization or pause
checks leave records and flags intact.

**batch_remove itself:** now returns `DualControlRequired` (code 54) if
`usernames.len()` exceeds the configured threshold, instead of executing —
below the threshold, or with the default threshold of `0`, `batch_remove`'s
behavior is completely unchanged.

## Timelocked role grants (Issue #220)

### `set_role_delay(secs: u64) -> Result<(), ContractError>`

Admin-only. Seconds a future `set_role` grant must wait before activation.
`0` (the default) keeps grants instant, so existing deployments are unchanged.

### `get_role_delay() -> u64`

Current delay in seconds.

### `set_role(target: Address, role: Role) -> Result<(), ContractError>`

Unchanged when the delay is `0`. When the delay is non-zero the grant is queued
instead of applied, and `RoleGrantPendingEvent` is emitted in place of
`RoleGrantedEvent`. The admin address itself is stored separately and is never
subject to this delay.

### `get_pending_role(target: Address) -> Option<PendingRoleGrant>`

`PendingRoleGrant { role: Role, activate_at: u64 }` — the queued grant, if any.
`activate_at` is the earliest activation timestamp, not an expiry deadline.
The pending record has no `expires_at` field and does not automatically
activate or expire when ledger time reaches that timestamp. Persistent-storage
TTL/archival is separate from role authorization (see [STORAGE_KEYS.md](STORAGE_KEYS.md)).

### `activate_role(target: Address) -> Result<(), ContractError>`

Admin-only. Applies a queued grant when ledger time is **at or after**
`activate_at` and emits the normal `RoleGrantedEvent`. Before that boundary
it returns `RoleGrantNotReady` without consuming the grant. Activation is
blocked while paused. An existing active role's `expires_at` remains an
independent, inclusive expiry boundary even when a replacement is queued.
A pending grant alone cannot renew an expired role.

- `NoPendingRoleGrant` (34) — nothing queued for `target`.
- `RoleGrantNotReady` (35) — timelock has not elapsed.

### `cancel_role_grant(target: Address) -> Result<(), ContractError>`

Admin-only. Drops a queued grant and emits `RoleGrantCancelledEvent`.
Cancellation works before, at, or after `activate_at` while the grant is
still pending, including while paused. `remove_role` also drops any queued
grant for the same address (subject to its pause guard). Repeated activation
or cancellation of a consumed grant returns `NoPendingRoleGrant` (34).

### Events

| Event | Fields |
|-------|--------|
| `RoleGrantPendingEvent` | `address` (topic), `role`, `admin`, `activate_at`, `timestamp` |
| `RoleGrantCancelledEvent` | `address` (topic), `admin`, `timestamp` |
| `GuardianChangedEvent` | `guardian: Option<Address>`, `admin`, `timestamp` |

## Provenance digests and build verification (Issues #224, #225)

`WasmProvenance` gains two optional digests:

```rust
pub struct WasmProvenance {
    // ... existing fields ...
    pub sbom_hash: Option<BytesN<32>>,
    pub source_hash: Option<BytesN<32>>,
}
```

### `set_provenance_digests(sbom_hash: Option<BytesN<32>>, source_hash: Option<BytesN<32>>) -> Result<(), ContractError>`

Admin-only. Records the digests for the currently deployed WASM. A `None`
argument leaves the stored value untouched. Fails with `ProvenanceMissing` (36)
when no provenance record exists.

### `assert_build(hash: BytesN<32>) -> Result<(), ContractError>`

Read-only pre-upgrade check comparing `hash` to `provenance.wasm_hash`.

- `ProvenanceMissing` (36) — nothing deployed via `upgrade` yet.
- `ProvenanceMismatch` (37) — hashes differ.

`upgrade` still checks the WASM hash exactly as before; `assert_build` is an
independent read that neither requires nor consumes an attestation.
