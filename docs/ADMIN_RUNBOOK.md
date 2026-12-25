# Admin Runbook

The admin role exists for off-chain GitHub verification and operational recovery.

Related docs: [SECURITY](SECURITY.md) · [ABI](ABI.md) · [DEPLOYMENT](DEPLOYMENT.md) · [EVENT_INDEXING](EVENT_INDEXING.md)

## Contents

- [Routine actions](#routine-actions)
- [Stellar Lab & CLI invoke recipes](#stellar-lab--cli-invoke-recipes) — one paste-ready
  `stellar contract invoke` + Lab note for **every admin op**
  - [Conventions & auth gotchas](#conventions--auth-gotchas)
  - [Pause & freeze](#pause--freeze-recipes) · [Guardian](#guardian-recipes) ·
    [Roles](#role-recipes) · [Verification](#verification-recipes) ·
    [Registry maintenance](#registry-maintenance-recipes) ·
    [Upgrade & attestation](#upgrade--attestation-recipes) ·
    [Multisig upgrade](#multisig-upgrade-flow-issue-301) ·
    [Admin transfer](#admin-transfer-recipes) · [Export](#export-recipes)
- [Storage TTL Maintenance (Keeper)](#storage-ttl-maintenance-keeper)
- [Emergency Pause Lifecycle](#emergency-pause-lifecycle)
- [Recovery notes](#recovery-notes)
- [Guardian Circuit Breaker (Issue #196)](#guardian-circuit-breaker-issue-196)
- [Wave Pause Checklist](#wave-pause-checklist)
- [Oracle Outage Incident Checklist](#oracle-outage-incident-checklist-issue-694)

## Routine actions

- Verify contributors only after confirming the GitHub identity off-chain.
- Revoke verification cleanly when contributor identities change or a registration is invalidated.
- Export registered records before large dashboard migrations.
- Keep the admin account in a secure wallet or multisig flow.

## Python operator client

The client in `scripts/trustbridge_client.py` provides typed wrappers around
the Stellar CLI for `get_address`, `get_stats`, paginated registry reads, and
batch operations. It uses only Python's standard library, so no package
installation is required beyond Python 3.10+ and the Stellar CLI.

The existing export command delegates to the Python implementation while
keeping its environment-variable interface:

```bash
CONTRACT_ID=C... SOURCE=admin NETWORK=testnet \
  ./scripts/export_registry.sh
```

Equivalent direct invocation:

```bash
PYTHONPATH=scripts python3 scripts/export_registry.py \
  --contract C... --source admin --network testnet \
  --output registry-export-testnet.json
```

The client passes `--send=yes` only for mutating batch methods. CLI failures,
non-JSON responses, pagination stalls, and malformed response shapes stop the
operation with an actionable error instead of being inferred with `grep` or
`jq`. Keep the Stellar CLI identity and network explicit for every operation;
the WASM hash remains independently checked by `make wasm-hash-pin`.

### Error handling and exit codes

`StellarCLIError` appends a `HINT:` line for common failure classes so the
next step is visible without re-reading CLI internals:

| Failure text (stderr) | Hint points at |
|---|---|
| RPC connect / reset / timeout / DNS | `--network` / `NETWORK`, RPC connectivity, retry with backoff |
| Contract ID not found | `CONTRACT_ID` and network-vs-deployment mismatch |
| Account missing / unfunded / insufficient balance | `SOURCE` funding on that network |
| `require_auth` / not authorized / signature | `--caller` must equal the signing `--source-account` |
| Contract paused | `is_paused` / `is_emergency_paused` before retrying writes |
| Rate-limited / overloaded RPC | Backoff, slower pacing, smaller `--page-limit` |
| CLI binary missing / not executable | Install `stellar-cli >= 26.x`, `PATH`, or `STELLAR=<path>` |
| Non-JSON CLI output | CLI version and live `<fn> --help` signature match |

Exit contract for `scripts/export_registry.py` and
`scripts/payout_allowlist.py` (both delegate to this client):

- `0` — success; the artifact was written.
- `1` — CLI/RPC failure, malformed response, pagination stall, or invalid
  response shape. The `ERROR:` line goes to stderr and carries the hint.
- `2` — argument/config errors via `argparse` (missing `--contract` /
  `CONTRACT_ID`, bad `--page-limit`).

These examples keep working unchanged — same environment-variable interface,
same commands as above. Only the failure output is richer.

---

## Stellar Lab & CLI invoke recipes

Every admin operation, with a paste-ready `stellar contract invoke` line and the
equivalent [Stellar Lab](https://lab.stellar.org) → **Invoke Contract** note.
Operators hit incidents by hand-assembling XDR in Lab and pasting it broken —
these recipes remove that step.

Signatures here track [`docs/ABI.md`](ABI.md). If the CLI rejects an argument
name, print the live spec for the deployed build and match it exactly:

```bash
stellar contract invoke --id "$CONTRACT_ID" --network "$NETWORK" -- --help
stellar contract invoke --id "$CONTRACT_ID" --network "$NETWORK" -- <fn> --help
```

For routine operations, use the [Makefile invoke targets](../README.md#common-admin-operations)
with `CONTRACT_ID` (or `CONTRACT`), `NETWORK`, and `SOURCE` set explicitly.
`make help` lists them. Set `SEND=no` to simulate before submitting; the direct
CLI recipes below show the equivalent submitted commands.

### Conventions & auth gotchas

| Item | Rule |
|---|---|
| **Env** | `CONTRACT_ID=C…`, `NETWORK=testnet\|futurenet\|mainnet`, `SOURCE=<CLI identity>` (must be **funded** on that network). |
| **Network passphrase** | The CLI derives it from `--network`. In **Lab**, set it explicitly — testnet: `Test SDF Network ; September 2015`; mainnet: `Public Global Stellar Network ; September 2015`; futurenet: `Test SDF Future Network ; October 2022`. A wrong passphrase produces a valid-looking XDR that every validator rejects. |
| **`--source-account` vs `caller` arg** | Two independent things. `--source-account` signs and pays the transaction. Functions like `verify`, `revoke_verification`, `batch_verify`, `batch_remove`, `set_bot_status`, `execute_admin_transfer` **also** take a `caller: Address` argument that the contract checks against the admin / role holder. They must normally be the **same** identity: pass `--caller "$ADMIN"` and sign with the admin identity. |
| **Admin is immutable** | Set once by `initialize`. It is never rotated in place — use the [admin-transfer](#admin-transfer-recipes) flow, which redeploys admin rights atomically. |
| **Role holders** | `verify` / `batch_verify` accept the admin **or** a `Role::Verifier` holder. `revoke_verification` accepts the admin **or** a `Role::Revoker` holder. A `Verifier` cannot revoke; a `Revoker` cannot verify. Everything else is admin-only. |
| **Pause interaction** | Most mutating admin ops return `Paused` (code 7) while the contract is paused. Exceptions that work while paused: `pause`, `unpause`, `set_paused`, `emergency_pause`, `clear_emergency_pause`, `attest_upgrade`, `clear_attestation`, `set_attestation_required`, `upgrade`, `migrate`, `extend_registry_ttl` (permissionless rent keeper — see below), and all reads. |
| **TTL extension during pause** | `extend_registry_ttl` is intentionally callable by anyone, paused or not (Issue #791). It only ever bumps a record's storage TTL — it cannot corrupt state — so gating it behind the pause flag would mean an emergency pause also starves the rent-keeper job and lets cold entries expire mid-incident. Keep the off-chain keeper running unmodified through a pause; do not add a pause check before calling it. Covered by `tests/extend_registry_ttl.rs`. |
| **Simulate first** | Drop `--send=yes` to simulate only — the CLI prints the result and diagnostic events without submitting. In Lab, use **Simulate** before **Sign & Submit**. Always simulate a role, pause, upgrade, or admin-transfer call before sending. |
| **WASM hash** | `upgrade` / `attest_upgrade` take the **hex** SHA-256 of the `.wasm` (`stellar contract install` prints it; `make wasm-hash-pin` checks it against `wasm-hash.pin`). Not the contract ID, not base64. |
| **No secrets in examples** | Never paste a secret seed into Lab's request body or a shell history. Use a named CLI identity (`stellar keys …`) or a hardware/multisig signer. |
| **Enums / tuples in CLI** | `Role` is passed by variant name: `--role Verifier`. Version tuples are JSON arrays: `--new-version '[1,1,0]'`. `Vec<String>` is a JSON array: `--usernames '["octocat","alice"]'`. |

---

### Pause & freeze recipes

See [Emergency Pause Lifecycle](#emergency-pause-lifecycle) for the full
procedure; these are the bare invoke lines.

#### `pause` — halt all mutations

```bash
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
  -- pause --reason-code 1
```

- **Auth:** admin only. **Works while paused:** yes (idempotent).
- **Lab:** Invoke Contract → `pause`, no args → Simulate → Sign with admin → Submit.
- Emits `PausedEvent`. Confirm with `-- is_paused` (expect `true`).

#### `unpause` — resume mutations

```bash
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
  -- unpause --reason-code 4
```

- **Auth:** admin only. Emits `UnpausedEvent`.
- **Gotcha:** if the emergency pause is *also* set, `unpause` alone does not
  resume writes — you must also `clear_emergency_pause`. Check both:
  `-- is_paused` and `-- is_emergency_paused`.

#### Pause rehearsal script

`scripts/simulate_pause.sh` exercises pause, verifies that a registration is
rejected specifically with the `Paused` contract error, unpauses, and verifies
that registration works again. It accepts a contract ID, optional network
(default `testnet`), optional source identity (default `default`), and the
`--i-understand-mainnet` acknowledgement:

```bash
./scripts/simulate_pause.sh "$CONTRACT_ID" testnet admin

# Mainnet and its `public` alias are refused unless explicitly acknowledged:
./scripts/simulate_pause.sh "$CONTRACT_ID" mainnet admin --i-understand-mainnet
```

The contract ID must be a 56-character Stellar contract StrKey (`C` followed
by 55 base32 characters). Missing, malformed, excessive, or unsafe arguments
exit `2` before invoking the CLI. After attempting the pause, the script
registers an exit cleanup that attempts `unpause --reason-code 4` on every
failure path; if cleanup fails, the script reports that the operator must
check `is_paused` and unpause manually. The rehearsal uses `pause` reason code
`1` (maintenance), `unpause` reason code `4`, and the repository's built-in
test identity/address. It submits real transactions: even with the mainnet
acknowledgement, it briefly pauses the live contract and attempts a test
registration. Use it only with explicit operational approval; it is not a
dry-run or an incident-response substitute. Set `STELLAR` to select a
non-default CLI executable.

Offline regression test:

```bash
make test-simulate-pause
# PASS: simulate_pause.sh validation, mainnet guard, happy path, and cleanup
```

#### `set_paused` — idempotent pause toggle (indexer-friendly)

```bash
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
  -- set_paused --paused true --reason-code 1
```

Use `--paused false --reason-code 4` to resume. Reason codes are `1`
maintenance, `2` security incident, `3` regulatory hold, `4` unpause, and
`99` other.

- **Auth:** admin only. Emits `PausedEvent` / `UnpausedEvent` **only on a state
  change** (Issue #197) — a no-op call is silent, which is what makes it safe
  to script.

#### `emergency_pause` — guardian-capable circuit breaker

```bash
stellar contract invoke --id "$CONTRACT_ID" --source-account guardian --network "$NETWORK" --send=yes \
  -- emergency_pause --caller "$GUARDIAN_ADDRESS"
```

- **Auth:** admin **or** the designated guardian. `--caller` must match the
  signing identity. Emits `EmergencyPausedEvent`; idempotent.

- **Timestamp semantics (Issue #1005):** `emergency_pause_timestamp` is set on
  the first activation and is not overwritten by an idempotent re-activation
  while already paused. `clear_emergency_pause` clears the active flag but
  retains the last activation timestamp for audit/reconciliation; the next
  activation after a clear records a new timestamp. The timestamp/flag are also
  exposed by `get_health_probes` (`emergency_paused`, `emergency_pause_ts`).

  | Step | `is_emergency_paused` | `emergency_pause_timestamp` |
  |------|-----------------------|-----------------------------|
  | Never paused (or `clear_emergency_pause` with nothing to clear) | `false` | `0` |
  | `emergency_pause` by admin **or** guardian at ledger time `T1` | `true` | `T1` |
  | Second `emergency_pause` (any authorized caller) at `T2` | `true` | `T1` (idempotent) |
  | `clear_emergency_pause` (and any repeat clear) | `false` | `T1` (kept) |
  | Re-pause at `T3` | `true` | `T3` |
  | Rejected call (guardian clear, removed guardian, intruder) | unchanged | unchanged |

  Pinned by `tests/emergency_pause_timestamp.rs`
  (`cargo test --test emergency_pause_timestamp`).

#### `clear_emergency_pause` — lift the circuit breaker

```bash
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
  -- clear_emergency_pause
```

- **Auth:** admin **only** — the guardian deliberately cannot clear it.
  Emits `EmergencyClearedEvent`.
- After clearing, verify both `is_emergency_paused` and `is_paused` are false
  before retrying writes; clearing the emergency flag does not clear a normal
  pause. Register and verify writes are available again once both flags are off.

---

### Guardian recipes

#### `set_guardian`

```bash
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
  -- set_guardian --guardian "$GUARDIAN_ADDRESS"
```

- **Auth:** admin only. Replaces any existing guardian.
- **Lab:** the `guardian` arg is a `G…` address string; no XDR wrapping needed
  in the Lab form.

#### `remove_guardian`

```bash
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
  -- remove_guardian
```

- **Auth:** admin only. After this, only the admin can `emergency_pause`.

> Capability table: [SECURITY.md guardian vs admin](SECURITY.md#guardian-vs-admin-capabilities-issue-635) — guardian can only `emergency_pause`; all upgrade, role-grant, and `batch_remove` paths are admin-only.

#### Guardian rotation during an incident (Issue #779)

`remove_guardian` and `set_guardian` are **single-admin-signature**
calls — there is no on-chain dual-control for guardian rotation, unlike
`batch_remove` (see [Dual-Control `batch_remove`](#dual-control-batch_remove-issue-219)).
Whoever holds the admin key can rotate the guardian unilaterally in one
transaction. Treat the steps below as an operational checklist, not an
on-chain guarantee — a compromised admin key defeats this procedure
entirely, so key custody is the real control here.

Rotate the guardian when: the guardian's signing key is suspected
compromised, the operator holding it is unreachable during an incident, or
responsibility is handing off to a different on-call operator.

1. **Confirm the current guardian** before changing anything:
   ```bash
   stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" \
     -- get_guardian
   ```
2. **Remove the old guardian first**, rather than overwriting it with
   `set_guardian` directly, when the old key is suspected compromised —
   this creates an auditable gap with no guardian at all rather than a
   single `set_guardian` call that silently replaces one key with another:
   ```bash
   stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
     -- remove_guardian
   ```
3. **Verify removal** by confirming `get_guardian` returns no address, and
   check the transaction's emitted events for `guardian_changed_event`
   with no guardian topic value (see `tests/remove_guardian_auth.rs` for
   the exact event-emission contract this locks).
4. **Set the new guardian** once the replacement's address is confirmed
   out-of-band (e.g. a second operator reads it back over a separate
   channel) — do not take a pasted address on faith during a live incident:
   ```bash
   stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
     -- set_guardian --guardian "$NEW_GUARDIAN_ADDRESS"
   ```
5. **Confirm the new guardian can pause**: have the new guardian run
   `emergency_pause` against a non-production or rehearsal contract if one
   is available, to confirm the key itself works before relying on it live.
6. **Record the rotation** — old guardian address, new guardian address,
   admin address that performed the rotation, timestamp, and reason — in
   the incident log, not only in the on-chain event history.

Since removal and re-set are both single-signature, the only time-critical
risk during rotation is step 2 → step 4: any `emergency_pause` need that
arises in that window must be performed by the admin directly, since no
guardian is set.

---

### Role recipes

`Role` values: `Admin`, `Upgrader`, `Verifier`, `Revoker`. Granting `Admin`
through `set_role` does **not** change `ADMIN_KEY` — it only adds the address to
role checks; use [admin transfer](#admin-transfer-recipes) to move the admin.

#### `set_role` — grant a role

```bash
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
  -- set_role --target "$TARGET_ADDRESS" --role Verifier
```

- **Auth:** admin only. Overwrites any existing role for `target`.
- **Lab gotcha:** enter the role as the plain variant name `Verifier` (the Lab
  form renders a dropdown / string field for `contracttype` enums) — not
  `{"Verifier":{}}` and not a number.
- Verify with `-- get_role --address "$TARGET_ADDRESS"` and
  `-- get_role_holders --offset 0 --limit 50`.

#### `remove_role` — revoke a role

```bash
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
  -- remove_role --target "$TARGET_ADDRESS"
```

- **Auth:** admin only. No-op if the address holds no role. Compacts the role
  index (later holders shift down one — restart any offset-based page walk).

---

### Verification recipes

#### `verify` — mark one contributor verified

```bash
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
  -- verify --caller "$ADMIN" --github-username octocat
```

- **Auth:** admin **or** `Role::Verifier` holder. `--caller` must equal the
  signing identity and hold the right. Confirm GitHub identity off-chain first.

#### `batch_verify` — verify a page of contributors

```bash
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
  -- batch_verify --caller "$ADMIN" --usernames '["octocat","alice","bob-smith"]'
```

- **Auth:** admin **or** `Role::Verifier`. Capped at `MAX_WRITE_BATCH` = 25.
- **Partial success:** unknown / already-verified entries are counted as
  `failed` and skipped; the batch does **not** abort. Inspect the returned
  `BatchSummary` — a `success_rate < 100` is informational, not an error.
- For large lists use `scripts/bulk_verify.sh` (see below).

#### `scripts/bulk_verify.sh` — paged `batch_verify` adapter (Issue #286)

```bash
CONTRACT_ID="$CONTRACT_ID" SOURCE=admin NETWORK="$NETWORK" \
  ./scripts/bulk_verify.sh --file usernames.txt \
  [--dry-run] [--yes] [--batch-size 25] [--pace-ms 500] \
  [--audit-log verify-audit.log] [--continue-on-error] [--no-batch]
```

- Reads usernames one per line (blank lines and `#` comments ignored) and
  calls `batch_verify` in pages of `--batch-size` (default and ceiling 25 =
  `MAX_WRITE_BATCH`).
- **Fallback:** if the deployed contract has no `batch_verify`, the script
  detects the CLI error on the first call, prints a note, and finishes the
  run with per-username `verify`. Force this with `--no-batch`.
- **Idempotency:** a per-batch `successful < total` is reported as `PARTIAL`
  (already-verified / unknown usernames), not a hard failure — it matches the
  contract's `BatchSummary` semantics. In fallback mode an `AlreadyVerified`
  error is likewise treated as success.
- `--dry-run` submits no transaction and logs the intended batches.
- `--audit-log` appends one JSON line per batch/username:
  `{"timestamp","scope","target","network","result","detail"}`.
- Exit code is non-zero if any username ended unverified.
- **Mainnet safety:** a run with `--network mainnet` that is not `--dry-run`
  needs an explicit confirmation, the same way `bulk_revoke.sh` does. Pass
  `--yes` (or `CONFIRM=yes` with `make bulk-verify`), or type `yes` at the
  prompt on an interactive terminal. A non-interactive run (stdin is not a
  TTY) without `--yes` is refused before any transaction is submitted, so a
  mistyped `--network` cannot mark contributors payable. `--dry-run` never
  submits a transaction and needs no confirmation.
- **Confirmation audit:** a confirmed mainnet run writes one extra audit line
  before any batch:
  `{"timestamp","scope":"run","target":"mainnet","network":"mainnet","result":"confirmed","detail":"confirmed via --yes|interactive prompt"}`.

#### `revoke_verification` — withdraw verification

```bash
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
  -- revoke_verification --caller "$ADMIN" --github-username octocat --reason-code 1
```

- **Auth:** admin **or** `Role::Revoker` holder (a `Verifier` cannot revoke).
- `reason_code` must be a `RevokeReason` code: `1` IdentityFraud, `2`
  CompromisedKey, `3` Regulatory, `4` DuplicateRegistration, `5` OperatorError,
  `6` GdprErasure, `99` Other. An unknown code fails `InvalidReasonCode`.
- Incident flow: detect → revoke → notify → audit export. Prefer this over
  `remove` when the goal is to stop trust fast without deleting the record.

#### `config_verification` — one-time verification config

```bash
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
  -- config_verification --caller "$ADMIN" --attestation github_att --expires-in 3600 --threshold 2
```

- **Auth:** admin only, and callable **once** — a second call fails
  `AlreadyInitialized`. `attestation` is a `Symbol` (≤ 9 chars, `[a-z0-9_]`).

---

### Registry maintenance recipes

#### `batch_remove` — admin-only bulk de-registration

```bash
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
  -- batch_remove --caller "$ADMIN" --usernames '["octocat","alice"]'
```

Or via Makefile:

```bash
make invoke-batch-remove \
  CONTRACT_ID=$CONTRACT_ID \
  SOURCE=admin \
  CALLER=$ADMIN \
  USERNAMES='["octocat","alice"]'
```

- **Auth:** strictly admin (unlike single `remove`, registrants cannot use it).
  Capped at 25. Returns a `BatchSummary`. Decrements total and verified counters
  for each removed record.

#### `repair_index` — dry-run and fix drifted counters

```bash
# Dry run first: writes nothing, just reports drift.
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=no \
  -- repair_index --apply false

# Only after reviewing the dry-run report: apply the fix.
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
  -- repair_index --apply true
```

- **Auth:** admin-only.
- **Dry run (`apply = false`) is a pure read** — it never writes `count` or
  `verified`, even when it finds no drift. Always run this first.
- **`apply = true` corrects both `count` and `verified` together in a
  single invocation** — there is no partial state where only one counter
  gets fixed; Soroban commits all of an invocation's storage writes or none
  of it. A call that finds no drift is a no-op even with `apply = true`.
- **Unauthorized callers:** `repair_index` authenticates with
  `admin.require_auth()` and has no extra caller argument. A non-admin signer
  or an unsigned call is trapped by the Soroban host before contract code
  runs, so no `UnauthorizedAttempt` audit entry is written and the counters
  are untouched. See [SECURITY.md § Index Repair](SECURITY.md#index-repair-repair_index)
  for why an on-chain audit signal is not available here (Issue #801).
- **Pending re-verify flags are untouched.** `repair_index` only rewrites
  `count` / `verified`; it never clears a `PENDING_REVERIFY_KEY` flag. After an
  index repair, still page through `get_pending_reverify(offset, limit)` and
  clear flags only with `verify` / `batch_verify`.
- See [SECURITY.md § Index Repair](SECURITY.md#index-repair-repair_index)
  for the full atomicity, dry-run-write, and pending-flag guarantees, and
  `tests/repair_index.rs` for the automated proof (`cargo test --test repair_index`).

#### `set_audit_config` / `get_audit_config` — audit trail settings (Issue #1084)

```bash
# Public read: current config, or the defaults if never set.
stellar contract invoke --id "$CONTRACT_ID" --network "$NETWORK" \
  -- get_audit_config

# Admin-only write.
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
  -- set_audit_config --caller "$ADMIN" --enabled true --max_events 100 --log_unauthorized true
```

- **Defaults** (before any `set_audit_config`): `enabled=true`,
  `max_events=1000`, `log_unauthorized=true`. `get_audit_config` needs no auth
  and returns these defaults even before `initialize`.
- **Auth:** contract admin only. Any other caller gets `NotAuthorized` (code
  3), the stored config is unchanged, no `AuditConfigChangedEvent` is emitted,
  and the attempt is logged as `UnauthorizedAttempt` (details
  `"set_audit_config"`) under the *current* config. Before `initialize` the
  call fails with `NotInitialized` (code 2). It is not pause-gated.
- **`max_events` bounds:** the value is stored as given, but the ring-buffer
  capacity used on every write is `max_events` clamped to
  `1..=MAX_AUDIT_LOG_ENTRIES` (100). `0` behaves as `1` (never "keep nothing");
  anything above 100, including the 1000 default, behaves as 100. There is no
  error for out-of-range values, so read back `get_audit_config` and
  `get_audit_logs` after a change.
- **Rotation:** lowering `max_events` trims the oldest entries right away,
  because the call itself appends an `AuditConfigChanged` entry. For example,
  setting `max_events=3` leaves the two newest earlier entries plus the
  `AuditConfigChanged` entry. Trimmed entries are gone from the contract;
  export `get_audit_logs` first if you need them. `get_audit_stats` counters
  are cumulative and are not reset by rotation.
- **Event:** a successful call emits `AuditConfigChangedEvent` with topic
  `admin` and data `{enabled, max_events, log_unauthorized, timestamp}`. The
  `AuditConfigChanged` log entry is written even when the call sets
  `enabled=false`, so switching the trail off always leaves a trace.
- Tests: `tests/audit_config.rs`, run with `make test-audit-config`
  (`cargo test --test audit_config`).

#### `set_bot_status` — flag / unflag a CI account

```bash
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
  -- set_bot_status --caller "$ADMIN" --github-username ci-bot --is_bot true
```

- **Auth:** the contract admin **or the record's own registrant** (the
  `stellar_address` on the record). Any other caller gets `NotAuthorized`; an
  unknown username gets `NotRegistered`; the call is rejected with `Paused`
  while the contract is paused. This matches the `set_bot_status` rows in
  `tests/auth_matrix.csv` and the ABI reference.
- Dashboards exclude `is_bot == true` records from human contributor stats.
  Note the arg is `--is_bot` (underscore), matching the ABI.

#### `get_bot_status` — permissionless bot flag read

```bash
stellar contract invoke --id "$CONTRACT_ID" --network "$NETWORK" \
  -- get_bot_status --github-username ci-bot
```

- Returns `true` or `false` for a registered account without requiring auth;
  returns `NotRegistered` for an unknown username and works while paused.

#### `adopt_network_tag` — tag a pre-network-tagging instance

```bash
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
  -- adopt_network_tag
```

- **Auth:** admin only. Records `env.ledger().network_id()` (SHA-256 of the
  passphrase) on an instance deployed before Issue #231. Fails
  `NetworkMismatch` if a different tag is already recorded. Read with
  `-- get_network_tag`.

---

### Staged WASM CLI recipes

The externally callable ABI functions are `stage_wasm`, `get_staged`,
and `clear_staged`. In particular, `commit_staged_wasm` is **not** an
exported function; `clear_staged_wasm` is only an internal Rust storage
helper. See [ABI staged WASM entrypoints](ABI.md#staged-wasm-entrypoints-issue-594),
[staged-slot security](SECURITY.md#staged-wasm-slot-issue-300), and
[malicious-hash threat model](SECURITY.md#staged-wasm-malicious-hash-threat-model-issue-804).

The hash below is the 32-byte hex WASM hash returned by
`stellar contract install`. `CONTRACT_ID`, `NETWORK`, and `ADMIN`
follow the [CLI conventions](#conventions--auth-gotchas).

```bash
# Install the candidate WASM and obtain its hash.
HASH=$(stellar contract install --wasm target/wasm32v1-none/release/trustbridge_contract.wasm \
  --source-account admin --network "$NETWORK")

# Stage the intended hash (admin or Upgrader); --caller must sign.
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
  -- stage_wasm --caller "$ADMIN" --wasm-hash "$HASH"

# Public read: inspect the staged hash before requesting an upgrade.
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" \
  -- get_staged

# Admin-only: retract a staged hash if the upgrade is cancelled.
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
  -- clear_staged --caller "$ADMIN"
```

Staging is advisory: absent a staged hash, ordinary upgrade rules still
apply. When a hash is staged, `execute_upgrade` must use that hash. A
non-admin `clear_staged` attempt fails with `NotAuthorized` and, under the
default audit config, records an `UnauthorizedAttempt` entry with details
`"clear_staged"`; the staged hash is not cleared (Issue #812).
`clear_staged` is idempotent and does not emit a clearing event for an
already-empty slot. It also removes any pending WASM attestation so a
cancelled/stale attestation cannot approve a different WASM staged later
(Issue #1006); removing an absent attestation is a no-op. These are separate
calls, not a `commit_staged_wasm` operation. The upgrade itself follows the
[upgrade and attestation](#upgrade--attestation-recipes) or
[multisig upgrade](#multisig-upgrade-flow-issue-301) recipe.

---

### Upgrade & attestation recipes

Full upgrade procedure: [DEPLOYMENT.md § Upgrade Window](DEPLOYMENT.md#upgrade-window-read-only-mode).
Order: `set_paused true` → (optional `attest_upgrade`) → `upgrade` → verify →
`set_paused false`.

#### `set_cooldown` — upgrade timelock

```bash
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
  -- set_cooldown --cooldown-seconds 86400      # 0 disables the timelock
```

- **Auth:** admin only. A non-zero cooldown makes both single-admin `upgrade` and multisig `execute_upgrade` fail
  `CooldownActive` until the interval since the last upgrade elapses.

#### `set_attestation_required` — require pre-declared hashes

```bash
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
  -- set_attestation_required --caller "$ADMIN" --required true
```

- **Auth:** admin only. When `true`, `upgrade` without a live matching
  attestation fails `AttestationRequired` (code 29). Default `false`. Fails
  with `NetworkMismatch` (code 30) if called against state tagged for another
  network.

- **Auth:** admin only. When `true`, an upgrade without an attestation record
  fails `AttestationRequired` (code 29). The regular `upgrade` path also checks
  the hash and expiry. Default `false`; available while paused. Clearing an
  attestation does not disable the flag. Multisig execution checks for a record
  but does not validate its hash or expiry; verify the proposal and attestation
  separately before approving or executing.
- **Alerting:** check this flag alongside `get_health().attestation_present`.
  `required=true` with `attestation_present=false` means upgrades are blocked
  until a fresh `attest_upgrade`; see
  [CONTRACT_HEALTH.md § Attestation divergence alert mapping](CONTRACT_HEALTH.md#attestation-divergence-alert-mapping-issue-848).
  Do not clear the flag to silence the page.

**Enablement checklist (do not flip the gate mid-Wave without all of these):**

1. **Stage/attest flow:** install the new WASM and record its hex SHA-256;
   call `stage_wasm --wasm-hash "$HASH"`, then `attest_upgrade` with an
   `expires_at` covering the whole upgrade window. Confirm both with
   `get_staged` / `get_attestation` before proceeding.
2. **Monitor:** watch `upgrade` failures for `AttestationRequired` (20),
   `UnattestedWasm`, `AttestationExpired`, and `StagedWasmMismatch` during the
   window; confirm the staged hash equals the attested hash and that
   `get_attestation_required` reads `true` after the flip.
3. **Disable criteria:** if the hash is wrong, the attestation expires, or the
   upgrade does not verify within the window, call
   `set_attestation_required --required false` (or `clear_attestation` and
   re-attest) while paused, then re-run the checklist. Flipping the gate
   without a live attestation bricks upgrades.

The checklist is enforced by `cargo test --test attestation_enablement_docs`.

#### `attest_upgrade` — declare the next hash in advance

```bash
HASH=$(stellar contract install --wasm target/wasm32v1-none/release/trustbridge_contract.wasm \
  --source-account admin --network "$NETWORK")     # prints the hex hash
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
  -- attest_upgrade --wasm-hash "$HASH" --expires-at 1893456000
```

- **Auth:** admin only. `expires_at` is a **Unix timestamp** and must be in the
  future (`AttestationExpired` otherwise). Single-use; publishing a new one
  replaces the old. While live, `upgrade` accepts only this hash.

#### `clear_attestation` — withdraw a pending attestation

```bash
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
  -- clear_attestation
```

- **Auth:** admin only. No-op if none pending. Read state with `-- get_attestation`.
- Successful upgrades also consume/remove the attestation automatically; `clear_staged` removes it on cancel. After cleanup, a required-attestation policy will reject upgrades until a fresh attestation is recorded.

#### `upgrade` — swap the executable

```bash
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
  -- upgrade --new-wasm-hash "$HASH"
```

- **Auth:** admin only. Fails `CooldownActive`, `StagedWasmMismatch` (code 39),
  `UnattestedWasm`, `AttestationExpired`, or `AttestationRequired` per the rules
  above. A staged-hash mismatch leaves the staged entry and provenance unchanged
  and emits no upgrade event.
  Records a `WasmProvenance` entry (read with `-- get_provenance`), emits
  `UpgradedEvent`. **Simulate first** — a bad hash bricks upgrades until fixed.

#### `migrate` — bump the stored schema version post-upgrade

```bash
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
  -- migrate --new-version '[1,1,0]'
```

- **Auth:** admin only. `new_version` must be strictly greater than the current
  (`InvalidVersion` otherwise). Runs any registered migration steps. Confirm
  with `-- get_version`.

---

### Multisig upgrade flow (Issue #301)

An on-chain M-of-N governance flow that sits alongside the single-signature
`upgrade` path. Instead of one admin key, a WASM upgrade requires a proposal,
`get_upgrade_threshold()` **distinct** approvals, and a delay window before it
can be executed. The proposer counts as one approval; the threshold defaults to
`1`, which behaves exactly like the old single-admin flow.

```text
proposer (admin or Upgrader) → propose_multisig_upgrade(wasm_hash, delay_secs)
                                                    ↓ UpgradeProposedEvent
  distinct signers (admin / Upgrader)
      → approve_upgrade(proposal_id)                 ↓ UpgradeApprovedEvent
  ... repeat until approvals ≥ threshold ...
  any admin or Upgrader → execute_upgrade(proposal_id)
      (after delay elapsed AND threshold met)        ↓ UpgradeProposalExecutedEvent
```

Only **one** proposal may be live at a time — cancel (admin-only, works even
while paused) before proposing a replacement. Emitted events are
`UpgradeProposedEvent` → `UpgradeApprovedEvent` (per approval) →
`UpgradeProposalExecutedEvent` **or** `UpgradeProposalCancelledEvent`. The
`UpgradedEvent` from the single-admin path is also published on execution, so
existing indexers see the swap.

**Auth matrix:**

| Step | Admin | `Role::Upgrader` | Random |
|------|-------|------------------|--------|
| `set_upgrade_threshold` | ✅ | ❌ | ❌ |
| `propose_multisig_upgrade` | ✅ | ✅ | ❌ |
| `approve_upgrade` | ✅ | ✅ | ❌ |
| `execute_upgrade` | ✅ | ✅ | ❌ |
| `cancel_upgrade_proposal` | ✅ | ❌ | ❌ |

**Operator flow** (threshold `2`, a 48 h delay, one admin + one Upgrader key):

```bash
# 1. Configure the threshold (admin only, once)
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
  -- set_upgrade_threshold --caller "$ADMIN" --threshold 2

# 2. Propose the upgrade (admin or Upgrader). wasm-hash is the hex SHA-256
#    printed by `stellar contract install`; delay-secs is the governance window.
HASH=$(stellar contract install --wasm target/wasm32v1-none/release/trustbridge_contract.wasm \
  --source-account admin --network "$NETWORK")
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
  -- propose_multisig_upgrade --caller "$ADMIN" --wasm-hash "$HASH" --delay-secs 172800

# 3. A DIFFERENT admin/Upgrader key approves (proposal ids are 0-based; read
#    the live proposal with `-- get_upgrade_proposal`).
stellar contract invoke --id "$CONTRACT_ID" --source-account upgrader --network "$NETWORK" --send=yes \
  -- approve_upgrade --caller "$UPGRADER" --proposal-id 0

# 4. Only after the delay has elapsed and the threshold is met:
stellar contract invoke --id "$CONTRACT_ID" --source-account upgrader --network "$NETWORK" --send=yes \
  -- execute_upgrade --caller "$UPGRADER" --proposal-id 0

# 5. Abort instead (admin only, any time before execution):
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
  -- cancel_upgrade_proposal --caller "$ADMIN" --proposal-id 0
```

Gotchas:

- `caller` must equal the signing identity, exactly as with `verify` /
  `batch_remove` — pass `--caller` and sign with the same key.
- **Simulate every step first** (`--send` omitted). `execute_upgrade` swaps real
  contract WASM; a bad `--wasm-hash` bricks the contract until another
  governance round can replace it.
- If a staged WASM slot is set (`stage_wasm` / `get_staged`), the proposal hash
  must match it or `execute_upgrade` fails with `StagedWasmMismatch` (code 39).
  The failed execution preserves the proposal and staged hash and does not write
  provenance or emit upgrade events. The single-admin `upgrade` entrypoint
  enforces the same mismatch error before writing provenance.
- `clear_staged` is **idempotent**. Admin-only. If nothing is staged (retry
  after an aborted upgrade, a second clear, or after `execute_upgrade` already
  emptied the slot), the call returns `Ok(())`, leaves no `stgwasm` instance
  key, and does **not** emit `StagedWasmClearedEvent`. A non-admin caller is
  rejected with `NotAuthorized` before any storage write. `stage_wasm` and
  `clear_staged` are sequential on-chain operations; the contract does not
  define extra concurrency beyond "last successful call wins".
- Execute fails with `UpgradeProposalDelayActive` while the delay is running and
  `UpgradeProposalInsufficientApprovals` until the threshold is met — both are
  transient, so retrying after more approvals / time is expected.
- Execute also enforces the upgrade timelock (`set_cooldown`): if a previous upgrade occurred and the cooldown window has not elapsed, `execute_upgrade` fails with `CooldownActive` (code 8). The pending proposal is preserved without corruption or partial state write. Operators can query `get_health` to verify that `cooldown_remaining_secs` decreases monotonically across ledger timestamps towards zero before retrying execution.
- `set_upgrade_threshold` **fails closed** with `ThresholdExceedsSignerCap`
  (Issue #795) if `--threshold` is greater than `MAX_UPGRADE_SIGNERS` (the
  hard cap on distinct approvers per proposal — currently 20). An impossible
  threshold would permanently freeze every future upgrade, since no proposal
  could ever collect enough approvals to execute. The call is rejected before
  any storage write, so the previous threshold is left unchanged.
  **Recovery:** if this is ever hit (e.g. a typo in `--threshold`), simply
  retry `set_upgrade_threshold` with a value `<= MAX_UPGRADE_SIGNERS`:
  ```bash
  # Rejected — exceeds the signer cap, previous threshold unchanged:
  stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
    -- set_upgrade_threshold --caller "$ADMIN" --threshold 9999

  # Recover by lowering the threshold to a reachable value:
  stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
    -- set_upgrade_threshold --caller "$ADMIN" --threshold 2
  ```
  There is no separate "add signers" step — this contract has no fixed
  signer roster; any admin/Upgrader-privileged address may approve a given
  proposal (see [multisig upgrade flow](#multisig-upgrade-flow-issue-301)).
  The only hard ceiling is `MAX_UPGRADE_SIGNERS` itself, so recovery is always
  "lower the threshold to something `<= MAX_UPGRADE_SIGNERS`".

- **Duplicate signer:** `approve_upgrade` rejects the proposer or any signer
  already in the live proposal with `UpgradeProposalAlreadyApproved`; the same
  signer is never counted twice.
- **Threshold boundary:** execution succeeds exactly when the count reaches
  the configured threshold (`>=`, not `>`). A proposal at `N - 1` approvals
  remains blocked by `UpgradeProposalInsufficientApprovals`; at `N` approvals
  it is eligible once the delay also elapses.

---

### Admin transfer recipes

Two-step, time-delayed handover (Issue #195). The current admin stays sole admin
for the whole window.

#### `propose_admin_transfer`

```bash
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
  -- propose_admin_transfer --new-admin "$NEW_ADMIN" --delay-seconds 172800
```

- **Auth:** current admin. Re-calling overwrites the pending proposal (fix a
  typo'd address or delay during the window). `new_admin` cannot be the zero
  address.

#### `cancel_admin_transfer`

```bash
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" --send=yes \
  -- cancel_admin_transfer
```

- **Auth:** current admin. No-op if nothing pending.
  Cancellation is idempotent: calling it twice, or canceling with no pending
  proposal, succeeds and leaves the transfer slot empty.

#### `execute_admin_transfer`

```bash
stellar contract invoke --id "$CONTRACT_ID" --source-account new-admin --network "$NETWORK" --send=yes \
  -- execute_admin_transfer --caller "$NEW_ADMIN"
```

- **Auth:** must be signed by **the proposed new admin**, and only after the
  delay elapses (`AdminTransferDelayActive` otherwise). Atomically rotates
  `ADMIN_KEY`, drops the old admin's `Role::Admin`, and grants it to the new
  admin. Check the pending proposal any time with `-- get_admin_transfer`.

---

### Export recipes

#### `get_all_registered` — full mapping in one call

```bash
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" \
  -- get_all_registered
```

- **Auth:** admin only (read). No `--send` needed. Does not scale — use the
  paginated form or the script below for a large registry.

#### `get_registered_paginated` — cursor export with the `verified` bit

```bash
stellar contract invoke --id "$CONTRACT_ID" --source-account admin --network "$NETWORK" \
  -- get_registered_paginated --cursor 0 --limit 100
```

- **Auth:** admin only (read). `limit` clamps to `MAX_PAGE_LIMIT` = 100; pass
  `--limit 0` (or omit it) to use `DEFAULT_PAGE_LIMIT` = 20. Loop until
  `has_more == false` / `next_cursor == null`. A cursor issued with `limit 0`
  is validated exactly like any other cursor — after a removal it returns
  `InvalidCursor`, so restart from `--cursor 0`.

#### `scripts/export_registry.sh` — assembled JSON snapshot

```bash
CONTRACT_ID="$CONTRACT_ID" SOURCE=admin NETWORK="$NETWORK" ./scripts/export_registry.sh
```

- Pages `get_registered_paginated` and writes a single
  `registry-export-<network>.json`. `SOURCE` must sign as the admin. Take an
  export **before** any bulk verify/remove or dashboard migration. The file
  includes the original per-page records and `merkle_root` values as well as
  the legacy flattened `records` list.

#### Verify exported pages offline (Issue #718)

Run the verifier on the captured file on an offline machine; it needs only
Python 3 and does not contact Stellar or require a signer:

```bash
python3 scripts/verify_merkle_export.py registry-export-testnet.json
```

The export must have been created by the current `export_registry.py`, which
records each page's records and the `merkle_root` returned by
`get_registered_paginated`. The verifier rebuilds the v1 leaves from canonical
username, `stellar_address` strkey, and `verified`, then applies the documented
domain-separated SHA-256 tree (odd nodes are promoted unchanged; an empty page
has a 32-byte zero root). Success prints verified page/record counts and exits
0. Missing roots, malformed page/record data, invalid root encodings, or a
root mismatch print an `ERROR` and exit non-zero. A mismatch means the
page's committed username/address/verified data changed or was paired with a
different page root; rerun the export and compare the captured file and
network/contract metadata. For authenticity, retain the expected page roots
from a trusted on-chain read or separate trusted record: the verifier proves
that a page matches its included root, not who supplied that root. Other
fields such as `registered_at` are not part of the Merkle leaf and are not
authenticated by this check.

#### `scripts/payout_allowlist.sh` — verified-only payout CSV (Issue #285 / #1008)

```bash
# Preferred (Makefile refuses empty NETWORK/CONTRACT_ID):
make payout-allowlist NETWORK=testnet CONTRACT_ID=C... [SOURCE=default] [EXPORT_FILE=allowlist.csv]

# Direct script (same behavior):
CONTRACT_ID="$CONTRACT_ID" NETWORK="$NETWORK" \
  ./scripts/payout_allowlist.sh [--output allowlist.csv] \
  [--include-unverified] [--include-bots] [--include-invalid-addresses]
```

- Pages the **unauthenticated** `get_public_paginated` read — no admin key;
  `SOURCE` can be any funded identity (defaults to `default`).
- Writes `payout-allowlist-<network>.csv` (or `OUTPUT_FILE`/`--output`).
  `PAGE_LIMIT`/`--page-limit` sets records per page (default `100`).
- Read-only; pagination completeness is enforced (a stalled cursor aborts).
  Payment submission is out of scope.

##### CSV format (Issue #1093)

The file is UTF-8, comma-separated, `\r\n` line endings, with one header row
followed by one row per kept record, in registry index order. Columns are
fixed and always in this order (`COLUMNS` in `scripts/payout_allowlist.py`):

| # | Column | Value |
|---|---|---|
| 1 | `github_username` | Registered GitHub username, as stored on-chain. |
| 2 | `payout_address` | Payout destination: the record's `payout_address`, or `stellar_address` when none is set. |
| 3 | `stellar_address` | The registered Stellar address. |
| 4 | `verified` | `true` or `false` (lower case) as read at export time; an expired verification reads `false`. |
| 5 | `registered_at` | Ledger timestamp (Unix seconds) of registration. |

Duplicate `payout_address` values are kept — each contributor gets its own
row — so dedupe or flag them during review rather than assuming uniqueness.

##### Skipped records and opt-in flags

Records are checked in this order; a record is counted once, under the first
rule that skips it:

| Skipped by default | Reason | Opt-in flag |
|---|---|---|
| Unverified (`verified=false`, including expired verifications) | A squatter registration must never be paid. | `--include-unverified` |
| Flagged as a CI bot (`is_bot`) | Bot accounts are not payout recipients. | `--include-bots` |
| `payout_address` not a Stellar account ID (`^G[A-Z2-7]{55}$`) | The contract would reject it on `set_payout_address`; a payment to it would fail or be lost. | `--include-invalid-addresses` |

Every run prints one summary line, which belongs in the payout ticket:

```text
Wrote 42 row(s) to payout-allowlist-testnet.csv (scanned 50, skipped 5 unverified, 2 bot, 1 invalid-address)
```

`scanned` equals rows written plus every skipped count. Use the opt-in flags
only with explicit treasury sign-off, and record which flags were used.

##### Formula escaping

CSV quoting protects delimiters, not spreadsheet formula execution. Any
string cell whose first non-whitespace character is `=`, `+`, `-` or `@` is
written with a leading `'` (for example `=HYPERLINK(...)` becomes
`'=HYPERLINK(...)`), so a username chosen by a registrant cannot run as a
formula when the CSV is opened in Excel, LibreOffice or Google Sheets. This
applies to every string column, including `payout_address` when
`--include-invalid-addresses` is used. Numeric cells (`registered_at`) are not
changed. A valid `G...` address never starts with these characters, so a
`'`-prefixed cell in an address column means it was invalid and was only
included by opt-in.

When reading the CSV programmatically, strip a single leading `'` before any
of `= + - @` to recover the on-chain value; never feed the escaped value back
into a contract call.

##### Verifying a CSV before payouts

1. Regenerate on a trusted machine against the intended `NETWORK` and
   `CONTRACT_ID`; never reuse an old file.
2. Check the header is exactly
   `github_username,payout_address,stellar_address,verified,registered_at`.
3. Check the summary line: `scanned` matches `get_stats().total` and the
   skipped counts are expected.
4. Without opt-in flags, every row has `verified=true` and a `payout_address`
   matching `^G[A-Z2-7]{55}$`; any cell starting with `'` needs investigation.
5. Spot-check a sample of rows against
   `stellar contract invoke ... -- get_public_paginated` for `payout_address`
   and `verified`.
6. Open the file in a spreadsheet only after the checks above, and never
   remove the `'` prefixes before payment tooling reads it.

Offline regression tests for all of the above: `make test-payout-allowlist`.

**Treasury review checklist (before handoff):**
- [ ] Confirm `NETWORK` and `CONTRACT_ID` match the intended deployment (no empty args; Makefile fails closed).
- [ ] Re-run export on a trusted machine and confirm row count matches `get_stats()`/expected recipients.
- [ ] Spot-check a sample of rows: `verified=true`, expected `payout_address` (or fallback `stellar_address`) is a valid `G...` address.
- [ ] Confirm no bot/squatter rows are present (default excludes `is_bot` and unverified; only include them with explicit sign-off).
- [ ] Keep the generated CSV + command + timestamp in the payout ticket for audit; do not treat a stale file as current state.

---

## Pre-Wave health probes (Issue #668)

Before opening a Wave, run `get_health_probes` (no auth, works while paused)
and confirm `paused: false` and `admin_set: true`; record `index_gen` so a
later jump flags unexpected removals. Field meanings and remediation are in
[`CONTRACT_HEALTH.md`](CONTRACT_HEALTH.md#pre-wave-probes-issue-668).

## Storage TTL Maintenance (Keeper)

Soroban persistent entries expire unless their TTL is extended. A registry with inactive contributors will silently lose its cold entries if not maintained.

### When to run it
Run the `ttl_keeper.sh` script at least every ~20 days (`KEEPER_INTERVAL`, two-thirds of the 30-day `TTL_THRESHOLD`) to walk the entire registry and bump the TTL of every registered contributor. Follow the [operator playbook](STORAGE_RENT.md#operator-playbook-ttl-extension-issue-660) for sizing, dry-run, verification, and archived-entry recovery.

```bash
# Preferred: the Makefile target, so contract id / source / network come from
# the same variables as every other operation (Issue #395).
make ttl-keeper CONTRACT_ID=C... SOURCE=keeper-identity NETWORK=testnet

# Preview without sending
make ttl-keeper CONTRACT_ID=C... SOURCE=keeper-identity TTL_KEEPER_DRY_RUN=true
```

**Notes:**
- **Permissionless**: You do not need to use the contract admin key for this. Any funded identity can pay the transaction fees to extend TTLs.
- **Batching**: The script reads the batch cap out of `src/batch.rs` at startup rather than hard-coding it, and refuses to start if it cannot. Override with `TTL_KEEPER_BATCH_SIZE` only to go *smaller*.
- **Dry-run**: `TTL_KEEPER_DRY_RUN=true` (or `--dry-run` when calling the script directly) walks the registry and prints the batches without submitting.
- **Exit status**: non-zero if any batch failed. Check it when running on a timer — a keeper that reports success while every batch failed lets the records expire silently.
- See [STORAGE_RENT.md](STORAGE_RENT.md#keeper-implementation) for the economics and [`tests/extend_registry_ttl.rs`](../tests/extend_registry_ttl.rs) for contract-side behaviour.

---

## Emergency Pause Lifecycle

In case of a detected security vulnerability, operational incident, or during maintenance windows, the contract admin can pause all state mutations.

> **Audit trail (Issue #397):** pausing and unpausing now write distinct
> `CONTRACT_PAUSED` / `CONTRACT_UNPAUSED` audit entries instead of a generic
> `ADMIN_ACTION`, so `get_audit_logs()` shows which direction the contract
> moved without correlating against the preceding entry. `revoke_verification`,
> `rename`, role changes and `upgrade` are recorded distinctly too — see
> [SECURITY.md](SECURITY.md#on-chain-audit-logging) for the full table.

### 1. Trigger Pause
To pause the contract:
```bash
stellar contract invoke \
  --id $CONTRACT_ID \
  --source-account admin-identity \
  --network testnet \
  --send=yes \
  -- pause
```
This sets the internal `Symbol("pause")` state to `true` and publishes a `PausedEvent`.

### 2. Restore Normal Operations (Unpause)
Once maintenance is complete or the incident is resolved:
```bash
stellar contract invoke \
  --id $CONTRACT_ID \
  --source-account admin-identity \
  --network testnet \
  --send=yes \
  -- unpause
```
This restores operations and publishes an `UnpausedEvent`.

### 3. Function Behavior During Pause

While the contract is paused, functions behave as follows:

| Gated & Blocked (Panics with `ContractError::Paused`) | Allowed (Read-only or non-mutating) |
|-------------------------------------------------------|--------------------------------------|
| `register`                                            | `is_paused`                          |
| `remove`                                              | `is_contract_paused`                 |
| `verify`                                              | `get_address`                        |
| `batch_verify`                                        | `has_record`                         |
| `revoke_verification`                                 | `get_role`                           |
| `set_role`                                            | `get_cooldown`                       |
| `remove_role`                                         | `get_version`                        |
| `upgrade`                                             | `version`                            |
| `migrate`                                             | `is_compatible`                      |
| `get_public_paginated`                                | `max_username_len`                   |
|                                                       | `is_username_valid`                  |
|                                                       | `usernames_match`                    |
|                                                       | `get_registered_page`                |
|                                                       | `get_all_registered`                 |
|                                                       | `get_registered_paginated`           |
|                                                       | `get_stats`                          |
|                                                       | `get_verified_count`                 |
|                                                       | `get_provenance`                     |
|                                                       | `get_attestation`                    |

*Note: Administrative read operations (`get_all_registered`, `get_registered_page`, `get_registered_paginated`) remain accessible to the admin to facilitate data export during maintenance.*

### 4. Simulation & Validation
You can simulate the entire pause/unpause flow using the provided Makefile target:
```bash
make simulate-pause-flow CONTRACT_ID=$CONTRACT_ID NETWORK=testnet SOURCE=admin-identity
```

### 5. Ops Resource & Performance Notes
- **Metered CPU/Memory Cost**: Initiating a pause/unpause uses minimal Soroban resources (~130,000 CPU instructions and ~10KB RAM) as it only mutates a single instance storage boolean flag and publishes one event.
- **Client Latency**: Client check integrations calling `is_paused` locally via RPC simulate in 0ms and consume no network gas.

---

## Recovery notes

If an admin key is rotated in a future contract version, announce the new admin address and keep the old deployment metadata available for auditors.

---

## Guardian Circuit Breaker (Issue #196)

The guardian is a designated address that can freeze writes without holding the
admin key, useful when the admin key is in cold storage or when a rapid
incident response is needed.

### Who can do what

| Action | Admin | Guardian |
|--------|-------|----------|
| `emergency_pause` (trip circuit breaker) | ✅ | ✅ |
| `clear_emergency_pause` (lift circuit breaker) | ✅ | ❌ |
| `pause` / `unpause` (normal pause) | ✅ | ❌ |
| `upgrade` | ✅ | ❌ |
| `set_guardian` / `remove_guardian` | ✅ | ❌ |

The guardian **cannot upgrade the contract** and **cannot clear the emergency
pause**. This intentionally requires a slower admin review before writes resume.

### 1. Designate a guardian

```bash
stellar contract invoke \
  --id $CONTRACT_ID \
  --source-account admin-identity \
  --network testnet \
  --send=yes \
  -- set_guardian --guardian $GUARDIAN_ADDRESS
```

### 2. Guardian trips the circuit breaker

```bash
stellar contract invoke \
  --id $CONTRACT_ID \
  --source-account guardian-identity \
  --network testnet \
  --send=yes \
  -- emergency_pause --caller $GUARDIAN_ADDRESS
```

Emits `EmergencyPausedEvent`. All mutating operations immediately return
`ContractError::Paused`.

### 3. Admin reviews and clears

After confirming the incident is resolved:

```bash
stellar contract invoke \
  --id $CONTRACT_ID \
  --source-account admin-identity \
  --network testnet \
  --send=yes \
  -- clear_emergency_pause
```

Emits `EmergencyClearedEvent`. Mutating operations resume only if the normal
pause (`PAUSED_KEY`) is also cleared.

### 4. Removing a guardian

```bash
stellar contract invoke \
  --id $CONTRACT_ID \
  --source-account admin-identity \
  --network testnet \
  --send=yes \
  -- remove_guardian
```

### Both flags set

If both the normal pause **and** the emergency pause are active, both must be
cleared before writes resume. Clear them in either order; the contract tests
both flags independently in `require_not_paused`.

`require_not_paused` is the **single** pause gate for every entry point: it
rejects with `ContractError::Paused` when either `PAUSED_KEY` (normal pause) or
`EMERGENCY_PAUSE_KEY` (emergency pause) is set. There is no emergency-only
gate — no entry point is blocked by the emergency pause while remaining open
during a normal pause (Issue #1043).

### Pause flag truth table (Issue #1075)

The two flags are independent, and so are their reads. `is_contract_paused` is
an alias of `is_paused` and reports the **normal** pause only — it returns
`false` during an emergency-only pause. Before retrying writes, check **both**
`is_contract_paused` (or `is_paused`) and `is_emergency_paused`.

| State | `is_contract_paused` / `is_paused` | `is_emergency_paused` | `emergency_pause_timestamp` | Writes |
|-------|------------------------------------|-----------------------|-----------------------------|--------|
| Neither | `false` | `false` | `0` (or last activation time) | allowed |
| Normal pause (`pause`) | `true` | `false` | unchanged | `Paused` |
| Emergency pause (`emergency_pause`) | `false` | `true` | activation time | `Paused` |
| Both | `true` | `true` | activation time | `Paused` |

Clearing one flag never clears the other: `unpause` leaves the emergency flag
and its timestamp in place, and `clear_emergency_pause` leaves the normal pause
in place. Writes resume only when both are clear. Pinned by
`tests/pause_flag_semantics.rs` (`cargo test --test pause_flag_semantics`).

## Wave Pause Checklist

Use this when freezing writes during an active Wave.

1. Announce freeze window start time, reason, and expected duration in
	contributor channels (dashboard banner, Discord/Telegram, GitHub discussion).
2. Call `set_paused(true)` (or `pause`) from the admin identity.
3. Confirm pause status with `is_paused`.
4. Share contributor-facing impact:
	- `register`, `remove`, `verify`, and other write paths return
	  `ContractError::Paused` (code `7`).
	- Read-only lookups remain available.
5. Keep updates periodic until unpause, including ETA changes.
6. After remediation, call `set_paused(false)` (or `unpause`).
7. Validate recovery: run a known-good `register` and a read call (`get_stats`
	or `get_address`) to confirm normal behavior is restored.
8. Post-incident note: include window duration, impacted functions, and
	follow-up actions.

---

## Role Expiry (Issue #221)

Off-boarded contractor and bot keys should not linger as live `Verifier` /
`Revoker` holders forever. `set_role` still grants a role with no expiry
(unchanged); `set_role_with_expiry` grants a time-bounded one.

```bash
# Grant a contractor Verifier access that lapses in 30 days
stellar contract invoke \
  --id $CONTRACT_ID \
  --source-account admin-identity \
  --network testnet \
  --send=yes \
  -- set_role_with_expiry --target $CONTRACTOR --role 3 --expires_at $(($(date +%s) + 2592000))
```

- Check what is set: `get_role_expiry --address $CONTRACTOR` — `None` means
  no expiry (or no role at all); `Some(T)` may already be in the past.
- Expiry is **lazy**. The role entry is not deleted when the clock passes
  `expires_at` — `get_role` (and every check built on it) just stops
  reporting it. Run `remove_role` afterward if you want the storage entry
  itself gone and the address dropped from `get_role_holders`.
- The contract admin's own identity is never affected by this. Only the
  RBAC-style `Role::Admin` grant (the one `initialize` sets alongside
  `ADMIN_KEY`) can expire, and only if you explicitly grant it with
  `set_role_with_expiry` — routine admin auth (`has_admin_role`,
  `get_admin`) reads a separate, immutable storage slot.
- Operational habit: when off-boarding a contractor or rotating a bot key,
  prefer `set_role_with_expiry` with a known end date over remembering to
  call `remove_role` manually later.

---

## Time-Bounded Verification (Issue #218)

A stolen or transferred GitHub account should not stay `verified` forever.
`config_verification`'s `expires_in` (seconds, one-time set) now drives an
actual expiry, checked against each username's last `verify()` timestamp.

- **Check effective status**: `is_verification_active --github-username
  octocat` — this is expiry-aware. `get_address --github-username octocat`
  returns the raw `ContributorRecord.verified` flag, which stays `true`
  after expiry until someone calls `revoke_verification` (lazy expiry — see
  [ABI.md](./ABI.md#time-bounded-verification-issue-218)). Payout and
  dashboard integrations should call `is_verification_active`, not read the
  raw flag, if `config_verification` has been used.
- **Renewal is automatic on re-verify**: calling `verify` again on a
  username whose prior verification has expired succeeds and refreshes the
  timestamp — it does not require an explicit `revoke_verification` first.
  A still-active verification is unaffected and still rejects a duplicate
  `verify` call with `AlreadyVerified`.
- **`get_stats` / `get_verified_count` are not expiry-aware** by design —
  they count the raw `verified` flag, not `is_verification_active`, so they
  stay an O(1) read. An operator watching for stale-but-unrevoked
  verifications should page through the registry and call
  `is_verification_active` per record, or track `get_verification_expiry`
  off-chain.
- If `config_verification` was never called, or was called with
  `expires_in = 0`, nothing in this section applies — verification behaves
  exactly as before this issue.

---

## Signed Export Attestation (Issue #223)

`export_registry.sh` produces a JSON page with no on-chain binding — a
compromised or careless export step could hand an auditor stale or edited
data with no way to detect it. `export_attestation(cursor, limit)` is the
admin-only companion read that binds the same page to a digest.

### Workflow for an air-gapped audit

1. **Online, admin-authenticated machine:** call `export_attestation` for
   each page (same `cursor`/`limit` loop as `export_registry.sh` already
   does against `get_registered_paginated`) and save both the page JSON and
   the returned `digest` / `version` / `ledger`.

   ```bash
   stellar contract invoke \
     --id $CONTRACT_ID \
     --source-account admin-identity \
     --network testnet \
     -- export_attestation --cursor 0 --limit 100
   ```

2. **Transfer** the saved output to the air-gapped machine by any channel —
   USB, printed QR, whatever the audit's threat model requires. There is
   nothing further to fetch from the network.

3. **Offline, on the air-gapped machine:** recompute the SHA-256 digest over
   the page's XDR encoding exactly as `export_attestation` does (see
   `storage::build_export_digest` in `src/storage.rs` for the reference
   implementation) and compare byte for byte against the saved `digest`. A
   mismatch means the JSON the auditor is holding does not match what the
   contract actually returned for that `cursor`/`limit` at `ledger`.

### What this is not

- **Not a threshold signature.** The digest is bound to the admin's
  authenticated read, not counter-signed by a quorum. Out of scope for
  Issue #223 by design.
- **Not a Merkle proof over the whole registry.** Each attestation covers
  one page; there is no root committing to every page at once. A
  registry-wide Merkle root can complement this later (Issue #27) without
  changing this function's shape.
- **Does not weaken the existing admin gate.** `export_attestation`,
  `get_registered_paginated`, and `get_all_registered` all still require
  admin auth — this issue only adds a binding on top of that export, it
  does not add a new unauthenticated way to read the registry.
- **An empty registry is not an error.** `page.records` is empty and
  `digest` is still a real, deterministic hash over that empty page —
  useful as a baseline attestation for a freshly deployed instance.

---

## Dual-Control `batch_remove` (Issue #219)

A single admin signature could previously delete up to `MAX_WRITE_BATCH`
(25) registrations in one call. Above a configurable size threshold, that is
no longer enough — the batch must be proposed by one admin-equivalent
address and executed by a **different** one.

### 1. Configure the threshold

```bash
stellar contract invoke \
  --id $CONTRACT_ID \
  --source-account admin-identity \
  --network testnet \
  --send=yes \
  -- set_batch_remove_threshold --threshold 10
```

Or via Makefile:

```bash
# Set threshold (0 to disable)
make invoke-set-batch-remove-threshold CONTRACT_ID=$CONTRACT_ID SOURCE=admin-identity THRESHOLD=10

# Inspect configured threshold
make invoke-get-batch-remove-threshold CONTRACT_ID=$CONTRACT_ID
```

`0` (the default) disables dual control entirely — every `batch_remove` call
executes directly regardless of size, identical to pre-#219 behavior. With a
threshold set, any batch **larger** than it (strictly greater; a batch
exactly at the threshold is unaffected) is rejected by `batch_remove` itself
with `DualControlRequired` and must go through the propose/execute flow
below.

### 2. Provision a second key *before* you need it

`execute_batch_remove` requires a caller that is the contract admin or holds
`Role::Admin`, and is a **different** address than whoever proposed the
batch. If the only admin-equivalent address is the contract admin itself,
a large batch can be proposed but never executed — grant `Role::Admin` to a
second, independently held key ahead of time:

```bash
stellar contract invoke \
  --id $CONTRACT_ID \
  --source-account admin-identity \
  --network testnet \
  --send=yes \
  -- set_role --target $SECOND_KEY --role 1
```

This is a deliberate design choice, not a bug: dual control that degraded
back to single-key execution whenever the second key was missing would not
be dual control. `cancel_batch_remove` remains available to abort a stuck
proposal — see [SECURITY.md](./SECURITY.md#dual-control-batch_remove-issue-219)
for the full threat-model note.

### 3. Propose, then execute from a different key

```bash
# Admin proposes
stellar contract invoke \
  --id $CONTRACT_ID --source-account admin-identity --network testnet --send=yes \
  -- propose_batch_remove --caller $ADMIN --usernames '["squatter1","squatter2", ...]'

# A DIFFERENT Role::Admin holder executes
stellar contract invoke \
  --id $CONTRACT_ID --source-account second-key-identity --network testnet --send=yes \
  -- execute_batch_remove --caller $SECOND_KEY
```

Or via Makefile:

```bash
# Admin proposes
make invoke-propose-batch-remove \
  CONTRACT_ID=$CONTRACT_ID \
  SOURCE=admin-identity \
  CALLER=$ADMIN \
  USERNAMES='["squatter1","squatter2"]'

# View pending proposal (read-only)
make invoke-get-pending-batch-remove CONTRACT_ID=$CONTRACT_ID

# A DIFFERENT Role::Admin holder executes
make invoke-execute-batch-remove \
  CONTRACT_ID=$CONTRACT_ID \
  SOURCE=second-key-identity \
  CALLER=$SECOND_KEY
```

`get_pending_batch_remove` shows what is queued (works while paused). A
proposal not executed within 24 hours (`BATCH_REMOVE_PROPOSAL_TTL_SECS =
86_400`) is treated as gone the next time anyone calls
`execute_batch_remove` — propose again if you still need it removed. The
boundary is inclusive: at exactly `proposed_at + 24h` the proposal is already
expired (`NoPendingBatchRemove`) and the slot is cleared; the same timestamp
allows a fresh `propose_batch_remove` to replace it, while a second proposal
before the boundary is rejected with `BatchRemoveProposalPending`.

### 4. Abort instead

```bash
stellar contract invoke \
  --id $CONTRACT_ID --source-account admin-identity --network testnet --send=yes \
  -- cancel_batch_remove --caller $ADMIN
```

Or via Makefile:

```bash
make invoke-cancel-batch-remove \
  CONTRACT_ID=$CONTRACT_ID \
  SOURCE=admin-identity \
  CALLER=$ADMIN
```

Available even while paused, so a stuck or mistaken proposal is never
trapped behind the same freeze that might be the reason to cancel it.

The full threshold / propose / execute / cancel / pause / auth behaviour is
covered by `tests/batch_remove_dual_control.rs`, which also asserts the
`BatchRemoveProposed` / `BatchRemoveExecuted` / `BatchRemoveCancelled` events.

**Both approvals are required.** After only the first approval
(`propose_batch_remove`), the usernames are still registered and
`get_pending_batch_remove` is `Some`. A second call from the *same* key
(`execute_batch_remove` by the proposer) is `NotAuthorized` and still
does not delete. Removal completes only when a **different** admin-equivalent
address executes. `tests/batch_remove_dual_control.rs::test_dual_control_batch_remove_requires_both_approvals`
is the regression for that state machine (Issue #439): it would fail if a
single-control bypass were introduced.

## Watchtower guardian (Issue #222)

The guardian is a **pause-only** key. It exists so incident response does not
require the upgrade key: whoever can freeze the contract cannot change its code.

| Action | Admin | Guardian |
|--------|-------|----------|
| `emergency_pause` | yes | **yes** |
| `clear_emergency_pause` | yes | no |
| `upgrade` | yes | no |
| `set_role` / `activate_role` | yes | no |
| `set_guardian` / `remove_guardian` | yes | no |

Every change to the guardian address emits `GuardianChangedEvent` (with
`guardian: None` on removal), so a rotation is visible to indexers.

### Designate or rotate the guardian

```bash
stellar contract invoke \
  --id $CONTRACT_ID --source-account admin-identity --network testnet --send=yes \
  -- set_guardian --guardian $GUARDIAN_ADDRESS
```

Setting a guardian replaces the previous one; the old address loses the ability
to pause on the same transaction.

### Freeze during an incident

```bash
stellar contract invoke \
  --id $CONTRACT_ID --source-account guardian-identity --network testnet --send=yes \
  -- emergency_pause --caller $GUARDIAN_ADDRESS
```

Unfreezing is admin-only (`clear_emergency_pause`) — a compromised guardian key
can cost availability, never a silent resumption.

### Remove the guardian

```bash
stellar contract invoke \
  --id $CONTRACT_ID --source-account admin-identity --network testnet --send=yes \
  -- remove_guardian
```

## Oracle Outage Incident Checklist (Issue #694)

Use this checklist when oracle-signed verification stops working (e.g. the
signing service is unreachable, a key is rotated, or proofs start failing with
`OracleProofNotAllowlisted` / `OracleProofExpired`).

### Step 1 — Pause the contract

Stop new writes immediately so stale or forged proofs cannot be accepted while
you investigate.

```bash
stellar contract invoke \
  --id $CONTRACT_ID --source-account admin-identity --network testnet --send=yes \
  -- pause --reason-code 2
```

Confirm: `-- is_paused` must return `true`.

### Step 2 — Rotate the oracle allowlist

Replace the compromised or stale key(s) with the new oracle public key(s).
An empty allowlist disables oracle-proof verification entirely; supply at least
one key to re-enable it.

```bash
# Rotate to a single new key (replace NEW_ORACLE_PUBKEY with the hex-encoded
# 32-byte Ed25519 public key of the replacement oracle):
stellar contract invoke \
  --id $CONTRACT_ID --source-account admin-identity --network testnet --send=yes \
  -- set_oracle_allowlist \
     --pubkeys '["<NEW_ORACLE_PUBKEY_HEX>"]'

# Verify the allowlist was set correctly:
stellar contract invoke \
  --id $CONTRACT_ID --network testnet \
  -- get_oracle_allowlist
```

- Supply multiple keys as a JSON array to allow rolling rotation without a
  verification gap: `'["<KEY_A>","<KEY_B>"]'`.
- An empty array `'[]'` disables oracle proofs completely. Only do this if you
  intend to fall back to admin/verifier attestation for all verifications.
- The allowlist is stored in instance storage; bump the contract's TTL if
  needed after a long pause (see [Storage TTL Maintenance](#storage-ttl-maintenance-keeper)).

### Step 3 — Communicate the outage

Notify downstream consumers before unpausing so they can hold submissions:

1. Post a brief incident note to your team channel with:
   - Incident start time (ledger sequence of the first failing proof).
   - Scope (which oracle key was affected).
   - ETA for restoration.
2. If `verify_with_proof` is a public endpoint, update your status page.
3. Record the old key(s) you removed in the incident log for post-mortem.

### Step 4 — Validate the new key end-to-end

Before unpausing, confirm the oracle service is signing with the new key and
that proofs pass. Use `--send=no` (simulate) to test without submitting:

```bash
# Simulate a verify_with_proof call with a fresh proof from the new oracle:
stellar contract invoke \
  --id $CONTRACT_ID --source-account any-account --network testnet \
  -- verify_with_proof \
     --github-username octocat \
     --proof '{"oracle_pubkey":"<NEW_KEY_HEX>","expires_at":<UNIX_TS>,"signature":"<SIG_HEX>"}'
```

A simulation that returns `Ok(())` (no error, no `OracleProofNotAllowlisted`)
confirms the allowlist is correct.

### Step 5 — Unpause and monitor

```bash
stellar contract invoke \
  --id $CONTRACT_ID --source-account admin-identity --network testnet --send=yes \
  -- unpause --reason-code 4
```

Confirm: `-- is_paused` returns `false` and `-- is_emergency_paused` returns
`false`. Monitor `verify_with_proof` calls for the next 15 minutes via
`scripts/event_indexer.sh` to confirm `VerifiedEvent` entries resume.

### Quick-reference card

| Step | Command | Expected outcome |
|---|---|---|
| 1 — Pause | `pause --reason-code 2` | `is_paused` → `true` |
| 2 — Rotate allowlist | `set_oracle_allowlist --pubkeys '[...]'` | `get_oracle_allowlist` returns new key(s) |
| 3 — Communicate | — | Team + status page notified |
| 4 — Validate | `verify_with_proof` (simulate) | No `OracleProof*` error |
| 5 — Unpause | `unpause --reason-code 4` | `is_paused` → `false` |

---

## Timelocked role grants (Issue #220)

`set_role` is instant while `get_role_delay()` is `0`. Once the admin sets a
delay, a grant is only *queued*: it is visible as `RoleGrantPendingEvent` and via
`get_pending_role(target)`, and takes effect only when `activate_role(target)` is
called after `activate_at`. `cancel_role_grant(target)` drops a queued grant, and
`remove_role(target)` drops it too.

The **admin role itself is the documented exception**: the admin address is
stored separately and is not granted through `set_role`, so it is never subject
to this delay.

```bash
# Opt in to a 24h delay on all future role grants
stellar contract invoke \
  --id $CONTRACT_ID --source-account admin-identity --network testnet --send=yes \
  -- set_role_delay --secs 86400

# Queue, inspect, then activate after the window
stellar contract invoke --id $CONTRACT_ID --source-account admin-identity --network testnet --send=yes \
  -- set_role --target $TARGET --role Verifier
stellar contract invoke --id $CONTRACT_ID --network testnet -- get_pending_role --target $TARGET
stellar contract invoke --id $CONTRACT_ID --source-account admin-identity --network testnet --send=yes \
  -- activate_role --target $TARGET
```

Subgraph consumers: `RoleGrantPendingEvent` handler mapping lives in
[docs/subgraph/README.md](subgraph/README.md) with the entity in
[docs/subgraph/schema.graphql](subgraph/schema.graphql); topic symbol coverage
is enforced by `scripts/check_event_topics.sh` over `scripts/event_indexer.sh`
`TOPIC_TABLE`. Dashboard state notes: [DASHBOARD_SYNC.md](DASHBOARD_SYNC.md).

### Stopping a bad grant inside the window (Issue #1078)

The delay is only useful if a grant can be stopped before it lands. During the
window, `cancel_role_grant(target)` (admin-only) drops the queued grant and
emits `RoleGrantCancelledEvent` (`address` topic, `admin`, `timestamp`); no role
is granted and a later `activate_role(target)` fails with `NoPendingRoleGrant`
(code 34, a typed error, never silent success). Cancelling an address with
nothing queued — never queued, already cancelled, or already activated — also
fails with `NoPendingRoleGrant` and emits nothing; an already-active role is
left untouched (use `remove_role` to revoke it).

```bash
stellar contract invoke --id $CONTRACT_ID --source-account admin-identity --network testnet --send=yes \
  -- cancel_role_grant --target $TARGET
```

| Step | Auth | Timing / result |
|---|---|---|
| `get_role_delay()` | none | `0` by default (grants are instant) |
| `set_role_delay(secs)` | admin | `0` restores instant grants |
| `set_role(target, role)` | admin | queues; `activate_at = now + delay`; emits `RoleGrantPendingEvent` |
| `activate_role(target)` | admin | `RoleGrantNotReady` before `activate_at`; succeeds **at** `activate_at` (inclusive) |
| `cancel_role_grant(target)` | admin | any time before activation, also after `activate_at` and while paused |

Neither a random address nor the grant's own target can activate or cancel it.
Covered through the generated contract client by the
`test_role_delay_client_*` tests: `cargo test --test role_lifecycle role_delay_client`.

## Address rotation delay (Issue #234)

`get_rotation_delay()` defaults to `0` (direct dual-auth address changes via
`register`). Once the admin sets `set_rotation_delay(seconds)`, an address
change must go through `request_address_rotation(github_username, new_address)`
→ wait → `execute_address_rotation(github_username)`, and `register` rejects a
direct change with `RotationRequired`. Only the admin can change the delay.

| Step | Auth | Result / event |
|---|---|---|
| `request_address_rotation` | current holder **and** `new_address` | `RotationRequestedEvent` with `executable_at = now + delay`; reads keep the current address |
| `execute_address_rotation` | `new_address` | `RotationNotReady` before `executable_at`; succeeds **at** `executable_at`; `RotationExecutedEvent`; verification cleared and username flagged pending re-verify |
| `cancel_address_rotation(caller, github_username)` | `caller` = current holder or admin | `RotationCancelledEvent` (`cancelled_by`); anyone else, including the incoming address, gets `NotAuthorized` |

After execution there is nothing left to cancel: `cancel_address_rotation`
returns `NoRotationPending` and the executed address stays in place. To stop a
rotation, cancel **before** `executable_at`.

```bash
# Arm a 24h delay, then cancel a rotation nobody asked for
stellar contract invoke --id $CONTRACT_ID --source-account admin-identity --network testnet --send=yes \
  -- set_rotation_delay --seconds 86400
stellar contract invoke --id $CONTRACT_ID --network testnet -- get_pending_rotation --github_username $GITHUB_USER
stellar contract invoke --id $CONTRACT_ID --source-account admin-identity --network testnet --send=yes \
  -- cancel_address_rotation --caller $ADMIN --github_username $GITHUB_USER
```

Covered through the generated contract client by
`tests/integration.rs::rotation_delay_client`:
`cargo test --test integration rotation_delay_client`. Threat model:
[SECURITY.md § Address Rotation Delay](SECURITY.md#address-rotation-delay-issue-234).
