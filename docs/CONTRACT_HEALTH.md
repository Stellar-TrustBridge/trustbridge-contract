# Contract Health Snapshot

This document describes the `get_health` function added in Issue #210.

Related docs: [ABI](ABI.md) · [ARCHITECTURE](ARCHITECTURE.md) · [DEPLOYMENT](DEPLOYMENT.md) · [FUTURENET_ONBOARDING](FUTURENET_ONBOARDING.md)

---

## Why it exists

Previously, an operator checking the contract's status had to make five separate
RPC calls:

1. `is_paused()` — is the circuit breaker active?
2. `version()` — what schema version is deployed?
3. `get_stats()` — how many total / verified registrations?
4. `get_cooldown()` — what is the upgrade timelock?
5. `get_attestation()` — is an upgrade attestation live?

Each call is a network round-trip. Dashboard load times, CI health probes, and
on-call scripts all paid that cost on every check.

`get_health` composes all five reads into a single call that returns one packed
`HealthSnapshot` struct.

---

## Function signature

```rust
pub fn get_health(env: Env) -> Result<HealthSnapshot, ContractError>
pub fn get_health_probes(env: Env) -> Result<HealthSnapshot, ContractError>
```

`get_health_probes` is a read-only alias of `get_health` used by post-init
deployment smoke scripts ([`scripts/futurenet_smoke_test.sh`](../scripts/futurenet_smoke_test.sh),
`make invoke-health-probes`, and [FUTURENET_ONBOARDING.md](FUTURENET_ONBOARDING.md#health-probes-smoke)).

### Properties

| Property | Value |
|----------|-------|
| **Auth** | None |
| **Mutates** | ❌ |
| **Works while paused** | ✅ |
| **Errors** | `NotInitialized`, `NetworkMismatch` |

The function intentionally works while the contract is paused — that is exactly
when operators need it most.

---

## HealthSnapshot type

```rust
pub struct HealthSnapshot {
    /// Whether the contract is currently paused.
    pub paused: bool,
    /// Schema version as [major, minor, patch].
    pub version: Vec<u32>,
    /// Total registered contributor count.
    pub total: u32,
    /// Verified contributor count.
    pub verified: u32,
    /// Configured WASM upgrade cooldown in seconds (0 = no cooldown).
    pub cooldown_secs: u64,
    /// Seconds remaining until the upgrade cooldown expires, or 0 if
    /// not in cooldown or no cooldown is configured.
    pub cooldown_remaining_secs: u64,
    /// Whether a non-expired upgrade attestation is currently live.
    pub attestation_present: bool,
}
```

---

## CLI usage

```bash
stellar contract invoke \
  --id $CONTRACT_ID \
  --network testnet \
  -- get_health
# Or post-init smoke alias:
make invoke-health-probes CONTRACT_ID=$CONTRACT_ID NETWORK=testnet
```

Expected output when healthy:

```json
{
  "paused": false,
  "version": [1, 1, 0],
  "total": 42,
  "verified": 17,
  "cooldown_secs": 86400,
  "cooldown_remaining_secs": 0,
  "attestation_present": false
}
```

---

## Pre-Wave probes (Issue #668)

`get_health_probes` returns the three checks operators run before a Wave.
Unlike `get_health` it never errors, so an uninitialized deployment reports
`admin_set: false` instead of `NotInitialized`.

```bash
stellar contract invoke --id $CONTRACT_ID --network testnet -- get_health_probes
```

Copy-paste post-deploy/upgrade steps and failure triage:
[DEPLOYMENT.md § Post-deploy health probe](DEPLOYMENT.md#post-deploy-health-probe-issue-863).

| Field | Healthy value | Unhealthy → action |
|-------|---------------|--------------------|
| `paused` | `false` | `true` → check `get_pause_reason`, then `unpause` per the runbook |
| `admin_set` | `true` | `false` → contract never initialized; run `initialize` before any Wave traffic |
| `index_gen` | stable between probes | unexpected jump → removals happened; re-sync dashboards (cursors are invalidated) |

---

## Choosing a probe & alert SLOs (Issue #756)

### Which probe to call

| Use case | Call | Why |
|---|---|---|
| Liveness / uptime check (monitoring, load balancer, status page) | `get_health_probes` | **Never errors**, so any failure is unambiguously transport or RPC, not contract state. Cheapest read. |
| Pre-Wave go/no-go gate | `get_health_probes` | Covers pause, initialization and index stability in one answer |
| Dashboard status panel, on-call triage, CI post-deploy check | `get_health` | Adds version, counts, upgrade cooldown and attestation |
| Indexer lag | `get_last_event_ledger` | Compare with your ingestion watermark (see [EVENT_INDEXING.md](EVENT_INDEXING.md)) |

### Error vs never-error semantics

| Situation | `get_health` | `get_health_probes` |
|---|---|---|
| Healthy, initialized | `Ok(HealthSnapshot)` | `HealthProbes { paused: false, admin_set: true, .. }` |
| Not initialized (wrong `CONTRACT_ID`, network, or fresh deploy) | `Err(NotInitialized)` (code 2) | `admin_set: false`. Never an error |
| Paused | `Ok`, `paused: true` | `paused: true` |
| RPC unreachable / simulation transport failure | CLI/RPC error, **no** contract error | same |

Rules that follow from this, and that avoid false pages:

1. **A contract error from `get_health` is a real signal.** The only one it can
   return is `NotInitialized`, so treat it the same as `admin_set: false`.
2. **Anything that is not a contract result is an RPC/infra problem**: timeouts,
   HTTP 5xx, `Error(Storage, ...)`, budget errors. Alert the infra on-call, not
   the contract on-call, and never on a single failed probe.
3. **Alert on `get_health_probes` field values, not on whether the call errored.**
   It is built to always answer.

### Suggested SLOs and alert thresholds

These are starting points for Wave operators. Tune them to your RPC provider and
traffic. Probe every **60 s** by simulation (`--send=no`); probes are read-only
and cost no fees.

| Signal | Condition | Severity | Notes |
|---|---|---|---|
| Probe availability SLO | ≥ **99.5 %** of probes return a contract result over 30 days | SLO | Failures here are RPC/infra (rule 2) |
| RPC unreachable | **3 consecutive** probe failures (≈ 3 min) | Warn → page at 10 min | A single failure is noise |
| Probe latency | p95 > **2 s** over 15 min | Warn | Usually RPC load; contract cost is constant |
| Not initialized | `admin_set: false` **or** `get_health` → `NotInitialized` | **Page** (critical) | Wrong ID/network after a deploy, or a deploy that never ran `initialize` |
| Unplanned pause | `paused: true` for > **5 min** outside a maintenance window | **Page** | Read `get_pause_reason`; follow [ADMIN_RUNBOOK.md](ADMIN_RUNBOOK.md) |
| Planned pause | `paused: true` inside a maintenance window | Info | Silence via window, don't disable the rule |
| Unexpected removals | `index_gen` changes with no scheduled removal/batch | Warn | Dashboards must re-sync; cursors invalidated |
| Count regression | `total` or `verified` decreases between probes outside a batch window | Warn | Removals/revocations; cross-check events |
| Unexpected upgrade window | `attestation_present: true` or `cooldown_remaining_secs > 0` outside a change window | Warn | Someone attested or upgraded; verify with the change log |
| Indexer lag | `get_last_event_ledger` − indexer watermark > **720 ledgers** (≈ 1 h) | Warn | See [EVENT_INDEXING.md](EVENT_INDEXING.md) |

**Caveat:** `cooldown_remaining_secs` counts from the last upgrade timestamp,
and that timestamp is `0` on a never-upgraded deployment. On real networks the
remaining time is therefore `0` until the first upgrade.

### Attestation divergence alert mapping (Issue #848)

`attestation_present` in `HealthSnapshot` is a **live-attestation check only**:
it is `true` exactly when a stored WASM attestation has `expires_at > ledger
timestamp`. It does **not** report the attestation policy. The policy is a
separate public read, `get_attestation_required()` (default `false`), documented
in [ABI.md § Attestation-Required Config](ABI.md#attestation-required-config-issue-198)
and changed by the admin-only `set_attestation_required` in
[ADMIN_RUNBOOK.md](ADMIN_RUNBOOK.md#set_attestation_required--require-pre-declared-hashes).
Alert on the **pair**, never on `attestation_present: false` alone.

| `get_attestation_required()` | `attestation_present` | Meaning | Alert |
|---|---|---|---|
| `false` | `false` | No attestation configured or published; default posture | **None** (healthy baseline) |
| `false` | `true` | Optional attestation live inside a change window | Info; Warn if outside a scheduled window (existing rule above) |
| `true` | `true` | Required, unexpired attestation live; upgrade can proceed | Info during a change window; Warn if it lingers after the window |
| `true` | `false` | **Divergence:** required flag set but no live attestation (never published, cleared, or expired) | **Page** if an upgrade is scheduled/in-flight; otherwise **Warn** and re-attest before the window. `upgrade`/staged-WASM paths fail closed with `AttestationRequired` (code 20), or `AttestationExpired` (code 12) if a stale hash was used |

Operator recovery: read `get_attestation()` for the stored hash/expiry, then
`attest_upgrade(hash, expires_at)` with the intended hash. Do **not** clear the
required flag to silence the alert; that would restore the unattested-upgrade
path. If the divergence appeared without a change record, treat it as a
potential admin-key or configuration incident and check
`AdminTransferProposedEvent` / recent upgrade events. The stored attestation is
cleared by `clear_attestation` and expiry is lazy, so a single `false` reading
after expiry is expected; the required flag is what makes it actionable.

Behaviour these rules depend on is pinned by
[`tests/health_probes.rs`](../tests/health_probes.rs):
`cargo test --test health_probes`.

---

## Edge cases

| Scenario | Snapshot behavior |
|----------|-------------------|
| Contract not initialized | Returns `NotInitialized` error |
| Contract paused | Returns normally; `paused: true` |
| Zero registrations | `total: 0`, `verified: 0` |
| Cooldown not yet elapsed | `cooldown_remaining_secs > 0` |
| Attestation present but expired | `attestation_present: false` |
| Never upgraded (no last_upgrade timestamp) | `cooldown_remaining_secs: 0` on real networks: counted from timestamp `0`, so non-zero only if ledger time < `cooldown_secs` |

---

## Counter & Flag Semantics (`verified`, `ever_verified`, `pending_reverify`, `is_bot`)

Health snapshots (`get_health`, `get_health_probes`) and registry stats
(`get_stats`, `get_verified_count`, `get_ever_verified_count`) expose distinct
metrics that must not be skewed by record flags:

| Metric / Flag | Meaning | Moves on `verify` | Moves on `revoke` / `remove` | Moves on `pending_reverify` / `is_bot` |
|---|---|---|---|---|
| `verified` (`get_verified_count`) | Live count of records with `record.verified == true` | `+1` on `false -> true` only | `-1` if record was verified | Never modified directly by flags |
| `ever_verified` (`get_ever_verified_count`) | Monotonic total of verifications ever granted (Issue #229) | `+1` on `false -> true` only | Unchanged (monotonic) | Unchanged |
| `pending_reverify` (`get_pending_reverify`) | Off-chain queue flag set when a **verified** user changes address (`register`, `register_sponsored`, `execute_address_rotation`) or renames (`rename`) | Cleared (`false`) | Cleared (`false`) on `remove` | N/A |
| `is_bot` (`set_bot_status`) | Off-chain payout/KPI filter flag for CI/automation accounts | Unchanged | N/A | Never alters `total`, `verified`, `ever_verified`, or `pending_reverify` |

Key invariants enforced by `tests/counter_proofs.rs` (`cargo test --test counter_proofs`):

- **`verified <= total`** and **`verified <= ever_verified`** at every quiescent state.
- **Re-verify flags do not skew counts:** setting `pending_reverify` reflects that `record.verified` was already reset from `true` to `false` on an address change or rename (decrementing `verified` by 1 while preserving `ever_verified`); clearing or reading `pending_reverify` never changes either counter, and re-registering an unverified user never sets `pending_reverify` or touches `verified` / `ever_verified`.
- **Bot flags do not skew counts:** toggling `set_bot_status` on verified, unverified, or pending-reverify records never alters `total`, `verified`, or `ever_verified`.
- **Failed operations are no-ops:** rejected `verify`, `revoke_verification`, `register`, `execute_address_rotation`, or `set_bot_status` calls leave all counters and flags untouched.

---

## Verification percentage semantics (Issue #978)

`src/utils.rs::calculate_verification_percentage(verified, total)` is the
shared helper used by `BatchSummary::new` for `success_rate` and by dashboards
deriving a percentage from `get_stats()` (`total`, `verified`). It never
panics and always returns a value in `0..=100`:

| Input | Result | Rule |
|---|---:|---|
| `total == 0` (any `verified`, including `u32::MAX`) | `0` | No division by zero; empty registry is 0% |
| `verified == 0` (`total > 0`) | `0` | Nothing verified is 0% |
| `verified >= total` (including `verified > total`) | `100` | Clamped to 100%, never overflows |
| `0 < verified < total` | `0..=100` | Rounded half-up: `(verified * 100 + total / 2) / total` in `u64` |

Examples: `1/2 = 50`, `1/3 = 33`, `2/3 = 67`, `1/6 = 17`, `5/6 = 83`,
`1/200 = 1` (0.5% rounds up), `1/201 = 0` (0.4975% rounds down). Large `u32`
values are computed through `u64` intermediates: `(u32::MAX / 2, u32::MAX) = 50`
and `(u32::MAX, u32::MAX) = 100`.

The public `Stats` / `HealthSnapshot` structs expose the raw `total` and
`verified` counters, not the percentage; callers must derive it with these
clamped semantics rather than dividing by `total` directly. Covered by
`src/utils.rs` percentage unit tests and
`tests/counter_proofs.rs::proof_percentage_from_stats_is_zero_total_safe_and_clamped`
(`cargo test --lib utils::tests` and `cargo test --test counter_proofs`).

---

## Migration from manual probing

Replace five calls:

```typescript
// Before
const paused = await contract.is_paused();
const version = await contract.version();
const stats = await contract.get_stats();
const cooldown = await contract.get_cooldown();
const attestation = await contract.get_attestation();
```

With one:

```typescript
// After
const health = await contract.get_health();
// health.paused, health.version, health.total, health.verified,
// health.cooldown_secs, health.cooldown_remaining_secs, health.attestation_present
```

---

## Dry-run repair report

Issue #811: before acting on a health snapshot or an export file, operators can produce a
read-only **dry-run repair report** with `scripts/validate_registry.sh`:

```bash
CONTRACT_ID=$CONTRACT_ID ADMIN_SOURCE=admin REPORT_FILE=repair-report.json \
  ./scripts/validate_registry.sh registry-export-testnet.json
```

The report proves two things without writing anything:

1. **Counter proofs** — `counters.onchain_total` / `counters.onchain_verified`
   come from a live `get_stats()` call and are compared against the counts
   derived from the export file (`export.total` / `export.verified`).
   `counters.parity` is `true` only when both match. A `false` parity means the
   export is stale or the registry counters drifted; do not use that export for
   a restore.
2. **Mismatch categories** — `mismatches.missing_onchain`,
   `address_mismatch`, `verified_mismatch`, and `missing_from_export` are
   stable counters corresponding to the human-readable diff lines. The last
   one is only populated when `ADMIN_SOURCE` is set, which is recorded in
   `admin_diff_enabled`.

`result` is `"ok"` only when every mismatch count is zero **and** counter
parity is `true` (or `null` when `get_stats()` was unavailable). `schema_version`
is `1`; parsers should reject unknown versions rather than guessing. The exact
field order and types are pinned in
[ABI.md § Dry-run repair report](ABI.md#dry-run-repair-report).

This is a snapshot, not a repair plan: the script never replays writes or calls
`compact_index`. Review every reported diff before using the normal
admin-invoke workflow described in [DEPLOYMENT.md](DEPLOYMENT.md#import--validate-issue-133).
## Invoke-trace playbook for operators (Issue #329)

`get_health` tells you the contract's *state*. When a specific
`stellar contract invoke` fails during an incident, use this section to read
the failure and map it to a cause. Error codes are the `u32` discriminants of
`ContractError` in [`src/error.rs`](../src/error.rs); the full table is in
[ABI.md → ContractError](ABI.md#contracterror-u32-discriminant).

### 1. Reproduce without submitting

Simulate first — it costs nothing and returns the same contract error:

```bash
stellar contract invoke --id "$CONTRACT_ID" --source "$SOURCE" --network "$NETWORK" \
  --send=no -- verify --caller "$CALLER" --github_username octocat
```

For more detail from the CLI (RPC requests, simulation result, diagnostic
events), add the global verbosity flags `--verbose` (`-v`) or
`--very-verbose` (`-vv`). Flag names vary between Stellar CLI releases —
confirm against `stellar contract invoke --help` for your installed version
(the repo targets 26.x) rather than copying flags from older guides.

### 2. Read the trace

A failed invoke surfaces the contract error as `Error(Contract, #N)` in the
CLI output and in the diagnostic events of the simulation / transaction
result. `N` is the `ContractError` code. Other shapes mean the contract never
returned its own error:

| Trace shape | Meaning |
|---|---|
| `Error(Contract, #N)` | Contract rejected the call — look up `N` below |
| `Error(Auth, InvalidAction)` / auth errors | Missing or wrong signature for a `require_auth` address (wrong `--source`, or the caller arg ≠ signer) |
| `Error(Storage, MissingValue)` / archived entry | Entry TTL expired — restore it, then run the TTL keeper ([STORAGE_RENT.md](STORAGE_RENT.md)) |
| `Error(Budget, ExceededLimit)` | CPU/memory budget exceeded — see [BENCHMARK_BUDGETS.md](BENCHMARK_BUDGETS.md); usually an oversized batch |
| `Error(WasmVm, ...)` | Contract trapped (panic / abort) — capture the full trace and escalate as a bug |

### 3. Common contract errors → likely cause → first action

| Code | Error | Likely cause during an incident | First action |
|---|---|---|---|
| 1 | `AlreadyInitialized` | Deploy script re-ran `initialize` against a live contract | None needed; contract is already set up |
| 2 | `NotInitialized` | Wrong `CONTRACT_ID` / network, or fresh deploy never initialized | Check `--id` and `--network`; `get_health` also returns this |
| 3 | `NotAuthorized` | Caller lacks the Admin/Verifier/Upgrader role, or role expired | `has_role` / role listing for the caller; see [ADMIN_RUNBOOK.md](ADMIN_RUNBOOK.md) |
| 4 | `NotRegistered` | Username never registered, removed, or typo | `get_address` for the username |
| 5 | `AlreadyVerified` | Duplicate verify (retry after a timeout that actually succeeded) | Treat as success; confirm with `get_address` |
| 6 | `NotVerified` | Revoke on an unverified username | Confirm state with `get_address` |
| 7 | `Paused` | Contract paused (maintenance or emergency) | `get_health` → `paused: true`; see pause procedure in [ADMIN_RUNBOOK.md](ADMIN_RUNBOOK.md) |
| 8 | `CooldownActive` | `upgrade` before the timelock elapsed, or per-user action cooldown | `get_health` → `cooldown_remaining_secs`; wait it out |
| 9 | `InvalidVersion` | `migrate` target not greater than current version | `version()`; fix the migration target |
| 10 | `InvalidRole` | Unknown role discriminant passed to a role call | Use the `Role` values in [ABI.md](ABI.md#role-u32-discriminant) |
| 11 | `InvalidUsername` | Empty, too long, or non-GitHub characters | `is_username_valid` for the input |
| 12 | `AttestationExpired` | Upgrade attestation lapsed before `upgrade` ran | Re-attest, then upgrade promptly |
| 13 | `UnattestedWasm` | Upgrade hash differs from the attested hash | Compare against `wasm-hash.pin` / attestation |
| 14 | `InvalidBatchSize` | Batch empty or larger than the configured max | Split the batch ([ABI.md → Batch size limits](ABI.md#batch-size-limits-issue-227)) |
| 15 | `InvalidReasonCode` | Unknown revoke reason code | Use a `RevokeReason` value |
| 16 | `ZeroAddress` | Zero/burn address supplied as a Stellar address | Fix the input address |

Codes above 16 (challenge, reservation, admin-transfer, allowlist,
provenance errors) are listed in the ABI table; `src/error.rs` is the source
of truth if the two ever disagree.
