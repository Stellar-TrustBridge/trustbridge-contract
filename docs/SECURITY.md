# Security

Security considerations for **trustbridge-contract**.

Related docs: [README](../README.md) · [ARCHITECTURE](ARCHITECTURE.md) · [DEPLOYMENT](DEPLOYMENT.md) · [ADMIN_RUNBOOK](ADMIN_RUNBOOK.md) · [SECURITY_POLINRIDER](SECURITY_POLINRIDER.md)

---

## Threat Model

### In Scope

| Threat | Mitigation |
|--------|------------|
| Impersonation (registering someone else's GitHub username) | `stellar_address.require_auth()` — only the address owner can register; cross-contract callers cannot impersonate the target address |
| Unauthorized removal | `caller` must auth as registrant or admin |
| Unauthorized admin-only actions | `admin.require_auth()` on `get_all_registered`, `get_registered_paginated`, `set_role`, `pause`/`unpause` |
| Unauthorized verification actions | `caller.require_auth()` on `verify` / `revoke_verification`; `caller` must be the admin or hold `Role::Verifier` (checked via `has_role_or_admin`) — any other caller gets `NotAuthorized` |
| Double initialization | `AlreadyInitialized` error |
| Admin storage mutated after init | No public setter writes `ADMIN_KEY` — only `initialize` does, gated by `AlreadyInitialized` (Issue #97) |
| Malformed or oversized username input | `InvalidUsername` error, checked before auth and before any write |
| Unicode / homoglyph username spoofing | Byte-wise ASCII validation rejects all non-ASCII bytes; see **Unicode Rejection Policy** section |
| Locale-dependent case-folding impersonation (e.g. Turkish dotted/dotless I, German eszett) | Byte-wise ASCII-true canonicalization (`b'A'..=b'Z' => b + 0x20`), byte-length invariant, independent of host locale rules; non-ASCII rejected; see [Locale-Independent ASCII-True Folding Algorithm](#locale-independent-ascii-true-folding-algorithm-issue-766) (Issue #766) |
| Writing registry state using the zero/burn address (reachable under `mock_all_auths` / sandboxes that skip `require_auth`) | `is_zero_address` checks reject zero registration and rotation destinations, role grant targets (`set_role`, `set_role_with_expiry`), verification/revocation/batch actors, the attestation-policy setter `caller` (`set_attestation_required`), and a zero pending rotation destination before mutation. Batch verification skips corrupt zero-bound records. Failures use `ZeroAddress` (code 16), before writes; pinned by `tests/zero_address.rs` and `tests/role_lifecycle.rs` (Issues #300, #755, #799, #882) |
| Public disclosure of unverified contributor addresses | `get_public_paginated` replaces unverified identity and payout addresses with the zero/burn address before export and Merkle hashing; see [Public export address redaction](#public-export-address-redaction-issue-627) |
| Writing registry state using the zero/burn address (reachable under `mock_all_auths` / sandboxes that skip `require_auth`) | `is_zero_address` checks reject zero registration and rotation destinations, verification/revocation/batch actors, and a zero pending rotation destination before mutation. Batch verification skips corrupt zero-bound records. Failures use `ZeroAddress` (code 16), before writes; pinned by `tests/zero_address.rs` (Issues #300, #755) |
| Consecutive-hyphen username bypass | `InvalidUsername` error — consecutive hyphens now enforced on-chain |
| Counter drift from rejected calls | Invariant property fuzzing, see [REGISTRY_INVARIANTS](REGISTRY_INVARIANTS.md) |
| Stale trust surviving a remove → re-register cycle (a new registrant inheriting the previous owner's verified status or address binding) | `remove` unconditionally clears the stored record; `register` on a removed username always starts a fresh, unverified record — see [Re-registration After Remove](#re-registration-after-remove) (Issue #93) |
| Compromised or unpinned RPC client dependency | Crate validation checklist below |
| Compromised Verifier key silently revoking payout eligibility | `Role::Verifier` and `Role::Revoker` are distinct — Issue #212 |
| Admin force-removing a name without a grace period | Challenge flow enforces on-chain `resolve_after` delay — Issue #214 |
| Off-boarded contractor or bot key lingering as a live `Verifier`/`Revoker` forever | Optional per-grant expiry via `set_role_with_expiry`, checked lazily by `get_role` — see [Role Expiry](#role-expiry-issue-221) |
| A mature pending role grant mistaken for an active or expired authorization | `activate_at` is an inclusive activation boundary, not an expiry deadline. Admin activation is still required; explicitly cancel or revoke unwanted queued grants. See [timelocked role grants](ABI.md#timelocked-role-grants-issue-220). |
| Stolen or transferred GitHub account staying `verified` (and payout-eligible) indefinitely | `config_verification`'s `expires_in` now drives an actual expiry, checked via `is_verification_active` — see [Time-Bounded Verification](#time-bounded-verification-issue-218) |
| Single compromised admin key wiping a large slice of the registry in one `batch_remove` call | Above a configurable size threshold, `batch_remove` requires a second, distinct admin-equivalent signature — see [Dual-Control batch_remove](#dual-control-batch_remove-issue-219) |
| Auditor trusting an unbound, unsigned `export_registry.sh` JSON dump | `export_attestation` binds a page to a SHA-256 digest, version, and ledger for offline comparison — see [Signed Export Attestation](#signed-export-attestation-issue-223) |
| Staged malicious WASM hash (operator key compromise, bad artifact, or swapped hash) | Staged slot is admin/Upgrader-only, publicly readable, and upgrade execution requires staged-hash consistency; attestation/provenance checks and dual-control multisig reduce single-key risk. See [Staged WASM malicious-hash threat model](#staged-wasm-malicious-hash-threat-model-issue-804). |

### Audit ring saturation (Issue #2)

The audit log is a ring buffer capped at `MAX_AUDIT_LOG_ENTRIES` (currently 100).
When full, new audit entries evict the oldest (FIFO). Stats counters
(`AuditStats.total_events`, `.registrations`, `.verifications`, etc.) continue
to increment monotonically even when the ring is saturated — they track all
events since deployment, not just the retained window.

**Wave attack scenario**: Sustained registration spam that exceeds
`MAX_AUDIT_LOG_ENTRIES` will fill the ring. The contract continues accepting
new entries without panic; the oldest entries are evicted; logs stay in
chronological order; and stats counters reflect the full attack volume.
An incident responder querying `get_audit_logs` sees only the most recent
`MAX_AUDIT_LOG_ENTRIES` events, but `get_audit_stats` reveals the total count.

**Operational expectations when saturated**:
- `get_audit_logs().len()` stays at `MAX_AUDIT_LOG_ENTRIES`.
- Oldest entries are silently evicted (no event emitted for eviction).
- `get_audit_stats().total_events` continues to grow beyond the ring size.
- Paging/sequence stability: logs remain in timestamp order after eviction.
- Setting `AuditConfig.max_events` to a smaller value caps the returned log
  size but does not stop stats counters from incrementing.

Covered by `tests/audit_capacity_stress.rs` (capacity, eviction, sequence
stability, monotonic stats under saturation).

### Export record binding (Issue #672)

Every `ExportPage.merkle_root` binds each exported record's username, Stellar
address, verified flag, and page position. Altering any of these fields,
reordering rows, or dropping a row after export produces a different root, so
a consumer recomputing the root with `merkle_leaf_hash` detects the tamper.
Locked by `tests/record_proof.rs::test_export_binding_rejects_tampered_records`.

### Public export address redaction (Issue #627)

`get_public_paginated` replaces both the identity and payout addresses of every
unverified contributor with the zero/burn address. This is a deliberate privacy
boundary: public dashboards and indexers can discover the username and
verification state without learning an unverified contributor's addresses.
The redaction is part of the export itself, not just a display convention.

The public page's Merkle root is calculated after redaction and commits to the
zeroed address values. It cannot be used to recover or prove an unverified
contributor's private address. Admin-only exports retain the stored address, so
their roots may differ from public roots for the same page window. Verify a root
against the exact page returned by the same endpoint; do not compare admin and
public roots as though their records were interchangeable. The behavior and
root impact are pinned by
`tests/merkle_export.rs::test_public_export_redacts_unverified_addresses_and_commits_to_redaction`.

### Out of Scope (handled off-chain)

| Concern | Responsibility |
|---------|----------------|
| GitHub identity proof | Admin verification workflow + TrustBridge dashboard |
| Username squatting policy | Social/process layer; contract allows first-come registration |
| Admin key compromise | Operational security; use multisig for admin address |
| GitHub username changes | Off-chain mapping updates; may require re-registration |

### Repository supply-chain scanning (PolinRider)

The repository is checked by a read-only malware scanner for PolinRider
supply-chain indicators (obfuscated loaders, fake font payloads, `folderOpen`
tasks). What it flags, the required CI check, how to run it locally, and how
to handle a finding are in
[SECURITY_POLINRIDER.md](SECURITY_POLINRIDER.md) — read it before re-running
or bypassing a scanner failure.

---


**Wave RBAC audit note (Issue #855):** A queued grant does not extend an
active role's expiry or confer new permissions. At `expires_at`, an active
role is unavailable even if a replacement is queued. Inspect pending grants
separately, and cancel stale requests explicitly; elapsed timelocks do not
purge them. Activation remains admin-only and blocked during pause.

## Cross-Contract Callers and Admin Exports

A sibling contract (for example, a payout contract) may call this registry
cross-contract. `src/version.rs` exposes `CROSS_CONTRACT_READ_MIN_VERSION` /
`Version::supports_cross_contract_reads()` so such a caller can assert
compatibility the same way it does for `batch_verify`.

### Cross-Contract Register is Denied (By Design)

**TL;DR:** `register()` has no replay-protecting nonce and **cannot** be called
cross-contract. A relaying contract can't satisfy `stellar_address.require_auth()`
for an address it doesn't control, so the call fails closed. This is structural:
the host authorization model denies it, not an explicit guard we added.

**Why this matters:** Integrators sometimes attempt to build an onboarding or
payout contract that calls `register` on behalf of contributors. This is
unsupported and will never work. Understanding why prevents invalid bug reports.

**What happens when a contract tries to call `register` cross-contract:**

1. The relaying contract invokes `registry.register(username, victim_address)`
2. `register` calls `victim_address.require_auth()`
3. The Soroban host checks authorization in the **calling contract's** context
4. The calling contract is **not** `victim_address` — it has no way to sign for
   an external address it doesn't control
5. Host aborts the invocation with missing auth (before `register` writes anything)

**Why there's no nonce:** `register` doesn't add a nonce field because
cross-contract register is already impossible. A nonce would only protect against
replay if a relaying contract could ever call `register` in the first place —
which it can't. Adding unused complexity (nonce storage, extra validation) for
a path that is structurally closed would waste instruction budget and confuse
integrators.

**Proof:** `tests/cross_contract_register_deny.rs` asserts that:
- A minimal sibling contract (`CallerContract`) that relays `register` to the
  registry on behalf of another address **panics** with missing auth
- The same `register` call succeeds when the real address owner signs directly
  (proving the denial is about cross-contract auth boundaries, not a broken
  `register`)

**If cross-contract register is ever introduced:** It would require:
1. A new `register_via_contract(nonce, proof)` entrypoint with explicit replay
   protection (a nonce)
2. An onboarding-contract allowlist or oracle proof of contributor identity
3. A major-version ABI change and security audit

Until then, **every contract** that attempts to call `register` cross-contract
fails auth, and that failure is deliberate. See `docs/SECURITY.md` for the
complete rationale.

### Read surface exposed to a contract caller (Issue #149)

These functions are read-only (no `.set` / `.remove`) and require **no
authorization** beyond the standard pause guard where noted, so a calling
contract can invoke them with no signature from the registry admin or any
registrant:

| Function | Notes |
|---|---|
| `get_address(github_username)` | Core identity lookup |
| `has_record(github_username)` | Cheap existence check |
| `get_record_proof(github_username)` | Light-client existence proof |
| `get_public_paginated(cursor, limit)` | Paginated read; returns `Paused` while the registry is paused |
| `get_stats()` | `{ total, verified, ever_verified }` |
| `get_verified_count()` / `get_ever_verified_count()` | Live / monotonic counts |
| `get_role(address)` | RBAC lookup, e.g. to gate a payout on `Role::Verifier` |
| `is_paused()` / `is_contract_paused()` | Pause-state check |
| `is_registration_in_cooldown(github_username)` | Cooldown-window check |
| `version()` / `is_compatible(major, minor, patch)` | Version handshake |
| `max_username_len()` / `is_username_valid(...)` / `usernames_match(...)` | Pure validation helpers |

The canonical copy of this list lives in `docs/ABI.md` §
*Cross-Contract Read Interface*; keep the two in sync.

### Admin exports are **not** part of that surface

`get_all_registered`, `get_registered_page`, and `get_registered_paginated`
each call `admin.require_auth()` before touching storage. A cross-contract
invocation executes in the **calling** contract's authorization context — it
cannot supply the registry admin's signature — so these calls fail auth when
invoked from another contract, regardless of the caller's identity or how the
test environment mocks auth. This is deliberate: the registry has no
"trusted contract" allowlist, so a widened export surface would let *any*
deployed contract exfiltrate the entire registry, not just an intended
consumer. A sibling contract that needs a bulk export must go through the
admin's own off-chain tooling.

This is enforced by tests, not left as a comment:
`tests/integration.rs::cross_contract_caller_cannot_run_get_registered_paginated`,
`…_get_registered_page`, `…_get_all_registered`, and
`cross_contract_public_read_surface_is_reachable` (the positive control), plus
`src/version.rs::test_export_paginated_requires_admin_auth`.

---

## Admin Key Management

### Guardian vs admin capabilities (Issue #635)

Guardian is a narrowly-scoped circuit-breaker key, not a second admin. Source
of truth is `src/lib.rs` (`emergency_pause` allows admin **or** guardian;
everything else below requires admin) and `tests/auth_matrix.csv`.

| Entrypoint | Admin | Guardian | Verifier | Notes |
|---|---|---|---|---|
| `emergency_pause` | ✅ | ✅ (exclusive non-admin path) | ❌ | Only entrypoint the guardian can call; matches `emergency_pause,guardian` allow row |
| `clear_emergency_pause` | ✅ | ❌ (`NotAuthorized`) | ❌ | Guardian deliberately cannot clear; admin review required |
| `set_guardian` / `remove_guardian` | ✅ | ❌ | ❌ | Guardian onboarding is admin-only; see [ADMIN_RUNBOOK guardian recipes](ADMIN_RUNBOOK.md#guardian-recipes) |
| `set_role` / `remove_role` / `set_role_with_expiry` / `activate_role` | ✅ | ❌ | ❌ | Guardian cannot grant roles, even to itself, unless it also holds admin |
| `upgrade` / `attest_upgrade` / `clear_staged` | ✅ | ❌ | ❌ | Admin-only upgrade and staged-slot clearing; `clear_staged` is idempotent |
| `stage_wasm` | ✅ | ❌ | ❌ | Admin or Upgrader-role holder; guardian/verifier alone cannot stage |
| `get_staged` | ✅ | ✅ | ✅ | Public read, no auth (also available to unauthenticated callers) |
| `propose_multisig_upgrade` / `approve_upgrade` / `execute_upgrade` | ✅ | ❌ | ❌ | Also callable by Upgrader-role holders, subject to proposal rules |
| `batch_remove` (incl. dual-control propose/execute) | ✅ | ❌ | ❌ | Large removes need admin, never guardian |
| `pause` / `unpause` | ✅ | ❌ | ❌ | Plain pause is admin-only; guardian path is `emergency_pause` only |

Notes: an expired guardian role behaves like any expired role (treated as
absent at auth time). Guardian onboarding: [ADMIN_RUNBOOK](ADMIN_RUNBOOK.md#guardian-recipes);
incident freeze flow: [ADMIN_RUNBOOK freeze during an incident](ADMIN_RUNBOOK.md#freeze-during-an-incident).

The admin address is **immutable** after `initialize` unless rotated via the
two-step admin transfer flow introduced in Issue #195.

### Two-step admin rotation (Issue #195)

Admin rotation is a **propose → delay → accept** flow. There is never a window
with two live admins:

1. **Propose** — the current admin calls `propose_admin_transfer(new_admin, delay_seconds)`.
   The proposal is written to chain and `AdminTransferProposedEvent` is emitted.
   During the delay the current admin remains the only admin.
2. **Observe / cancel** — watchers have `delay_seconds` to detect and respond.
   The current admin may call `cancel_admin_transfer()` at any point before
   execution to abort the proposal (emits `AdminTransferCancelledEvent`).
   A second `propose_admin_transfer` call overwrites the first — useful for
   correcting a typo during the window.
3. **Accept** — after the delay elapses, the **proposed new admin** calls
   `execute_admin_transfer(caller)` and signs. `ADMIN_KEY` is atomically
   rotated: the old admin's `Role::Admin` entry is removed and the new admin
   receives it. `AdminTransferExecutedEvent` is emitted.

Threat-model properties:
- A compromised admin key can only propose a transfer, not execute it — the
  candidate address must also sign `execute_admin_transfer`.
- Self-transfer is not explicitly blocked (the admin may rotate to themselves
  with a delay), but produces no effective change.
- The zero/burn address is rejected at proposal time (`ZeroAddress`).
- Pause during a pending proposal does not affect the proposal storage — the
  delay timer continues. However, `execute_admin_transfer` checks
  `require_not_paused`, so execution is blocked while paused.
- `get_admin_transfer()` exposes the pending proposal for monitoring.
- `has_admin_role(caller)` reports only the **stored** admin (`ADMIN_KEY`). It
  is `false` for a `Role::Admin` holder that is not the stored admin, stays
  with the outgoing admin while a proposal is pending, and flips atomically on
  execution.
- After execution the previous admin loses every admin-only capability: each
  entrypoint gated on the stored admin (`pause`, `set_role`, `set_guardian`,
  `add_reserved`, `propose_admin_transfer`, exports, …) refuses a call signed
  only by the previous admin, and `emergency_pause` returns `NotAuthorized`.

`execute_admin_transfer` failure modes (no state change, no
`AdminTransferExecutedEvent`):

| Condition | Result |
|---|---|
| No pending proposal (never proposed, cancelled, or already executed) | `NoPendingAdminTransfer` (28) |
| `caller` is not the proposed `new_admin` (including the current admin) | `NotAuthorized` |
| Ledger time is before `executable_at` | `AdminTransferDelayActive` (27) |
| `caller` did not sign | Host auth failure |
| Contract paused | `Paused` (7) |
| `caller` is the zero address | `ZeroAddress` (16) |

On success exactly one `AdminTransferExecutedEvent` is published with the new
admin as its topic and `previous_admin` / `timestamp` as data.

Covered through the generated contract client in `tests/auth_matrix.rs`
(Issue #1081):

```bash
cargo test --test auth_matrix admin_transfer
cargo test --test auth_matrix has_admin_role
cargo test --test auth_matrix previous_admin_loses_every_admin_only_capability
```

### Legacy note (pre-#195)

Before Issue #195, `ADMIN_KEY` was set once in `initialize` with no
transfer API. Rotation meant redeploying a new instance. The immutable-admin
design and its regression tests are preserved: `test_double_initialize_rejected_after_successful_init`,
`test_issue_97_second_initialize_rejected_with_different_admin`, and
`test_issue_97_admin_unchanged_across_unrelated_operations` continue to pass.

Recommendations:

- Use a **multisig** or **smart account** as the admin G-address
- Set a meaningful `delay_seconds` (e.g. 86400 = 24 h) to give watchers time
  to detect unexpected proposals
- Never commit private keys or seed phrases
- Monitor `AdminTransferProposedEvent` in your indexer

### Two-step WASM upgrade (Issue #198)

The attestation flow (`attest_upgrade` → `upgrade`) is optionally enforceable
on-chain via `set_attestation_required(true)`.

The table below describes the single-admin `upgrade` path:

| `attestation_required` | No attestation published | Attestation matches | Expired / mismatch |
|------------------------|--------------------------|--------------------|--------------------|
| `false` (default) | Upgrade proceeds (unattested) | Upgrade proceeds (attested) | `AttestationExpired` / `UnattestedWasm` |
| `true` | `AttestationRequired` (code 29) | Upgrade proceeds (attested) | `AttestationExpired` / `UnattestedWasm` |

Setting `required = true` means:
- A hot admin key cannot swap the WASM binary in a single step — it must first publish the hash via `attest_upgrade`, wait for watchers, then call `upgrade` with the same hash.
- Clearing attestation (`clear_attestation`) does not disable the policy; calling either upgrade path without an attestation fails with `AttestationRequired`.
- The cooldown still applies independently.
- **Network-id binding:** `set_attestation_required`, `attest_upgrade`, and `clear_attestation` all enforce `require_initialized` / `require_matching_network` (`NetworkMismatch`, code 30), preventing cross-network replay or weakening of `attestation_required` if state is stood up on another ledger. Covered by `tests/network_mismatch.rs`.

The `get_attestation_required()` read (no auth) exposes the current config
for monitoring and client-side enforcement; `set_attestation_required(caller,
required)` is admin-only and recorded in `tests/auth_matrix.csv` alongside
every other setter/getter pair, including an explicit unauthorized-caller
negative row (Issue #790). A rejected gate change is also an
`UnauthorizedAttempt` audit entry with `details = "set_attestation_required"`
when `AuditConfig.log_unauthorized` is enabled; it cannot disable or weaken
the existing gate. Covered by `tests/audit.rs`.

The attestation-policy setter rejects the zero/burn address as `caller` with
`ZeroAddress` (code 16) before `require_auth` and before any write, so
`mock_all_auths` / sandbox runs cannot toggle the gate using the burn address.
Both rejection paths (enabling and clearing a live flag) and the valid-admin
positive control are pinned in `tests/zero_address.rs` (Issue #882).

The flag defaults to `false`, and its admin setter remains available while
paused. The regular `upgrade` path checks the attestation's hash and expiry;
multisig execution currently checks only that an attestation record exists,
not that its hash matches the proposal or that it is unexpired. Clearing the
record does not disable the flag. Wave operators must not treat this flag alone
as proof that a multisig proposal matches an active attestation; independently
verify the proposal hash and attestation before approving or executing it.

**Threat scenarios:**
- *Compromised admin key attempts silent upgrade*: `upgrade` fails with `AttestationRequired` unless an attestation for that exact hash was published first (observable on-chain by watchers).
- *Attacker publishes a forged attestation*: They still need admin auth on `attest_upgrade`, so a compromise of the admin key is the prerequisite — the same threat as before, but now visible before the swap.
- *Attestation expired before upgrade*: `AttestationExpired` is returned; the stale record is cleared. The admin must re-attest with a new `expires_at`.

### Staged WASM slot (Issue #300)

`stage_wasm(caller, hash)` writes the intended next binary to the on-chain
staged slot before the upgrade transaction is submitted. Any observer can
call `get_staged()` (no auth) to confirm what is coming.

When a hash is staged, `upgrade` and `execute_upgrade` both reject a
mismatching hash with `StagedWasmMismatch` (code 34). With nothing staged,
both paths are unaffected.

**How this differs from attestation:**

| | Attestation (`attest_upgrade`) | Staged slot (`stage_wasm`) |
|---|---|---|
| Expiry | Yes (`expires_at`) | No (permanent until cleared or consumed) |
| Required flag | Optional (`set_attestation_required`) | Advisory — never blocks if absent |
| Error on mismatch | `UnattestedWasm` (code 13) | `StagedWasmMismatch` (code 34) |
| Who reads it | Anyone | Anyone |

Use both together for maximum transparency: stage the hash first (public
notice, no expiry), then attest it (time-bounded, optionally required).

`clear_staged` is admin-only even though `stage_wasm` accepts `Role::Upgrader`.
A rejected clear records an `UnauthorizedAttempt` audit entry (details
`"clear_staged"`) under the default audit config and leaves the staged hash in
place; no `StagedWasmClearedEvent` is emitted. Operators can suppress those
entries with `set_audit_config(..., log_unauthorized = false)` (see the
suppression note in the audit section above). Covered by
`tests/multisig_upgrade.rs::test_clear_staged_by_upgrader_records_unauthorized_attempt`
and `test_clear_staged_by_random_records_unauthorized_attempt`.
### Public pending re-verification listings (Issue #860)

`get_pending_reverify(offset, limit)` returns a `Vec<String>` of **GitHub
usernames** whose verified record changed Stellar address and is awaiting
re-verification. It is an unprotected read (`Auth: None`) in `docs/ABI.md`
and `docs/abi.json`; there is no admin-only variant and no secret in the
response — no Stellar addresses, tokens, emails, or attestations are exposed.
GitHub usernames are already public identity identifiers and are intentionally
enumerable on-chain so any dashboard can reconcile its queue.

**Policy:** treat the on-chain list as public-but-sensitive operational data.
The contract cannot hide it; dashboards that consume it must decide how widely
to display it:

- Internal operator tooling may show the full paginated queue behind its own
  SSO/ACL. Public status pages should show aggregate counts only, not usernames.
- Do not join the username list with off-chain payout/KYC data in a public view.
  A visible "awaiting re-verification" badge can be read as an account in a
  transitional state and used to target takeover or social-engineering attempts
  during a Wave.
- Redact usernames in logs, screenshots, and incident reports unless the
  audience needs them to complete the re-verification. The list is not a
  secret, but avoid publishing a ready-made target list.
- The flag is cleared by `verify`/`batch_verify` and on `remove`, so listings
  converge; a stale entry is a sync problem, not a permission leak.

This matches the ABI auth surface (no auth, read-only, works while paused) and
the dashboard workflow in
[DASHBOARD_SYNC.md § Pending Re-verification](DASHBOARD_SYNC.md#pending-re-verification-issue-208).
No contract auth or on-chain visibility changes are part of this issue.

### Staged WASM malicious-hash threat model (Issue #804)

**Threat:** an attacker (or compromised privileged operator) stages or
executes a malicious WASM hash that contains backdoored verification,
exfiltration, or registry-corruption logic.

| Stage | Risk | Mitigations / controls | Residual risk / operator action |
|---|---|---|---|
| Hash selection/build | Malicious or tampered artifact is produced off-chain | Reproducible builds, pinned toolchain, review release commit, compare `wasm-hash.pin` / SBOM/source digests before install | Supply-chain compromise before hashing; require independent build/review for production |
| `stage_wasm` | Malicious hash is publicly staged as “next” | Admin or `Role::Upgrader` auth required; paused contracts reject staging; `get_staged()` makes intent observable; `clear_staged()` allows admin retraction | Upgrader key compromise can stage bad hash; monitor `WasmStagedEvent` and alert on unexpected stagers/hashes |
| `attest_upgrade` / attestation policy | Hash is approved too quickly or without review | `attest_upgrade` is admin-only; `set_attestation_required(true)` enforces pre-declared hash; attestation can expire and be cleared | If admin key is compromised, attestation can also be compromised; use multisig/threshold governance and external review window |
| `upgrade` / `execute_upgrade` | Malicious hash becomes executable code | `upgrade` checks attestation/cooldown/admin auth; `execute_upgrade` checks staged-hash consistency, delay, threshold approvals, and distinct signers; mismatches fail with typed errors | Single-key admin path remains high risk when threshold/cooldown/attestation are disabled; use multisig threshold >=2 for production |
| Post-apply | Malicious WASM starts affecting writes or reads | Pause on anomaly, use provenance/health/version probes, rollback/forward-fix to known-good hash, retain audit/event trail | State already mutated by malicious code may need manual incident response; keep backups/exports and rehearsed rollback procedure |

**Required operator controls for Wave upgrades:**

- Keep `set_attestation_required(true)` enabled for production where possible.
- Use multisig upgrade threshold >= 2 with distinct key holders.
- Treat `stage_wasm`/attestation events as security alerts, not routine logs.
- Verify hash provenance (release commit, CI artifact hash, `wasm-hash.pin`,
  SBOM/source digests) before staging/attesting.
- Rehearse rollback/forward-fix and keep a known-good hash available.

### On-chain M-of-N multisig upgrade (Issue #301)

The `propose_multisig_upgrade` → `approve_upgrade` (×N) → `execute_upgrade`
flow adds on-chain multi-party authorisation for WASM upgrades.

**Properties:**

- `get_upgrade_threshold()` is the required number of distinct approvals
  (default `1` — existing single-admin behavior, no breaking change).
- The proposer counts as one approval; additional `approve_upgrade` calls add
  to the total.
- `execute_upgrade` is blocked until the delay elapses **and** approvals ≥
  threshold.
- An attacker who steals one key cannot execute an upgrade if `threshold ≥ 2`
  — they would need to compromise M distinct key-holders simultaneously.
- Any admin may `cancel_upgrade_proposal` at any time, including while paused.
- At most one proposal is live at a time.

**Scope:** This flow covers upgrade proposals only.  Other admin functions
remain single-admin at the contract level.  For full multi-party admin
governance, use a Stellar multisig account as the admin address (recommended
in any case — see [Admin Key Management](#admin-key-management)).

See [ADMIN_RUNBOOK.md — Multisig Upgrade Flow](ADMIN_RUNBOOK.md#multisig-upgrade-flow-issue-301)
for paste-ready CLI recipes and the complete error reference.



When pause mode is active, guarded entry points fail with
`ContractError::Paused` (code `7`). This avoids partial-wave behavior where
some state writes continue while others are frozen.

Paused function matrix:

| Function | Behavior while paused |
|---------|------------------------|
| `register` | Rejected with `Paused` |
| `remove` | Rejected with `Paused` |
| `verify` | Rejected with `Paused` |
| `revoke_verification` | Rejected with `Paused` |
| `upgrade` | Rejected with `Paused` |
| `migrate` | Rejected with `Paused` |
| `set_role` / `remove_role` | Rejected with `Paused` |

Allowed while paused:

| Function | Behavior while paused |
|---------|------------------------|
| `get_address`, `has_record`, `get_record_proof`, `get_stats`, `get_verified_count`, `get_ever_verified_count` | Allowed read-only lookups |
| `get_public_paginated` | **Allowed (Issue #294).** Public read — an indexer/dashboard must keep syncing during a pause. The `require_not_paused` gate that used to sit here was removed. |
| `get_all_registered`, `get_registered_page`, `get_registered_paginated` | Allowed, but **require admin auth** — see the conformance matrix in [ARCHITECTURE.md](ARCHITECTURE.md#public-reads-vs-pause-conformance-matrix-issue-294) |
| `get_health`, `is_paused`, `is_contract_paused`, `get_pause_reason`, `version`, `get_version`, `is_compatible` | Allowed status and compatibility reads |
| `pause`, `unpause`, `set_paused` | Allowed admin controls for freeze lifecycle |

The full, test-enforced list of public reads that must succeed while paused is
the conformance matrix in
[ARCHITECTURE.md](ARCHITECTURE.md#public-reads-vs-pause-conformance-matrix-issue-294),
checked by `test_conformance_public_reads_available_while_paused` in
`tests/integration.rs`.

---

## Registration Integrity

- Registering a username requires the Stellar address owner to sign
- Sponsored registration via `register_sponsored` requires both the sponsor's signature (`sponsor.require_auth()`) and the registrant's signature (`stellar_address.require_auth()`).
  > [!IMPORTANT]
  > **Why the sponsor cannot skip address auth:** If a sponsor could register a username on behalf of a Stellar address without that address owner's signature, a malicious sponsor could link a victim's GitHub username to a different Stellar address they control, hijacking their future rewards/payouts. Requiring the registrant's signature ensures self-auth protection is never bypassed.
- Re-registration with a new address resets verification status
- There is no on-chain proof of GitHub ownership at registration time — verification is a separate admin step
- Wave #49 locks the address-update invariant: after a verified username is
  re-registered to a different Stellar address, the record becomes unverified,
  the verified count decreases, and any later `verify()` applies to the new
  address only.

### Registration cooldown enforcement

The contract enforces per-username action rate-limiting during `register()`:

- When `cooldown` is non-zero, `register()` checks whether `is_in_cooldown()` is true for `github_username`.
- If the configured cooldown window has not elapsed since the username's last mutating action, `register()` fails with `CooldownActive` (code 8).
- Upon a successful `register()`, the username's last action timestamp is updated via `set_last_action()`. `verify()` and the username/address-change paths stamp it the same way.
- First-time registrations have no recorded prior action timestamp (0), allowing initial registration to succeed immediately.

**Enforcement is inline and automatic.** There is no public `record_action`
entry point. An earlier build exported an unauthenticated
`record_action(github_username)` timestamp setter; because it required no auth,
any caller could push an arbitrary username into cooldown and block its
registration. It was removed in Issue #296. `is_registration_in_cooldown()`
remains as the read-only view of the enforced state.

### Bot Account Registration and Flagging (Issue #644)

Bot/CI accounts are **not denied at registration time**. A bot account
registers like any other contributor; the mitigation is a post-registration
flag, `is_bot`, set through `set_bot_status` (Issue #236) by the contract
admin or the registrant itself. This is deliberate: legitimate CI bots
(e.g. release automation, Wave tooling) must be able to register when policy
allows, and a username-pattern deny list at `register` would either block
those accounts or chase an endless stream of novel bot names.

Every deny path that *does* exist on the bot-flag surface returns a
documented, stable `ContractError` code so dashboard and bot-mitigation
pipelines can classify failures without parsing messages:

| Path | Condition | Error | Code |
|------|-----------|-------|------|
| `set_bot_status` | Caller is neither the admin nor the record's registrant | `NotAuthorized` | 3 |
| `set_bot_status` | `github_username` is not registered | `NotRegistered` | 4 |
| `set_bot_status` | Contract is paused (checked before any bot logic) | `Paused` | 7 |
| `register` / `register_sponsored` | Contract is paused | `Paused` | 7 |
| `register` / `register_sponsored` | Username fails GitHub shape validation | `InvalidUsername` | 11 |

Additional invariants:

- **The flag survives re-registration.** `register` copies `is_bot` from the
  existing record; a bot cannot shed its flag by re-registering, and a
  legitimate CI bot keeps its flag across an address refresh.
- **Unauthorized `set_bot_status` attempts are audit-logged.** The
  `NotAuthorized` path calls `record_unauthorized_attempt` (Issue #412), so
  probing against the bot-flag surface appears in `get_audit_logs` and bumps
  `AuditStats.unauthorized_attempts`.
- **`BotStatusChangedEvent`** is emitted on every successful flag change so
  dashboards can exclude `is_bot == true` records from human contributor
  stats (see [DASHBOARD_SYNC.md](DASHBOARD_SYNC.md)).

Covered by `tests/integration.rs`
(`test_set_bot_status_unauthorized_returns_stable_code`,
`test_set_bot_status_unregistered_returns_stable_code`,
`test_set_bot_status_paused_fails_before_bot_logic`,
`test_bot_flag_preserved_across_reregistration`) and the unit tests in
`src/lib.rs` (`test_bot_set_by_unauthorized_fails`, …).

---

## Username Squatting Mitigations

Because Soroban handles GitHub registrations permissionlessly (first-come, first-registered), there is a risk of username squatting (someone registering another contributor's GitHub username to redirect their rewards). TrustBridge uses a multi-layered security model to mitigate this risk.

### 1. Mandatory Admin Verification Gate
Registration alone does **not** grant payout readiness. Payout systems and the TrustBridge dashboard require a contributor record to be **verified** before rewards can be disbursed.
- Verification is performed by the contract admin or a designated verifier after confirming ownership of the GitHub account off-chain (e.g., via OAuth or a cryptographic proof).
- The verifier validates that the registered Stellar address matches the authenticated GitHub user.
- If a squatter registers a name, they cannot pass this verification gate since they cannot prove ownership of the corresponding GitHub account.

### 2. Double-Auth Transfer Protection (Self-Auth)
If a user registers a username and later needs to transfer it to a different Stellar address, the contract requires **both** of the following to authorize the transaction:
1. The new Stellar address.
2. The currently registered Stellar address.
This prevents a third party from maliciously taking over a registered username.

### 3. Contributor Dispute & Resolution Flow
If a rightful owner discovers that their GitHub username has been squatted on-chain:
1. **Report**: The owner reports the dispute to the TrustBridge administrators (off-chain).
2. **Revocation/Removal**: The admin verifies the owner's identity, then calls `remove` to delete the squatter's record from the contract registry.
3. **Re-registration**: The rightful owner registers their correct Stellar address.
4. **Re-verification**: The admin verifies the new record.

### FAQ: "Someone registered my GitHub name, what should I do?"
- **Will they receive my payouts?** No. Payouts require the record to be verified. The squatter cannot pass the admin verification check.
- **How do I reclaim my username?** Open a support ticket / dispute with the TrustBridge administrators. They will remove the squatter's record so you can register your address.
- **Does the contract verify my GitHub handle automatically?** No. There is **no on-chain verification proof** of GitHub identity at registration time. Verification is entirely off-chain/administrative.

### Username Length/Charset Fuzzing (Issue #848)

`fuzz/fuzz_targets/username_length_charset.rs` drives both `register` and
`register_sponsored` with `[path_selector][username bytes]`. It checks that
accepted names are ASCII and at most `MAX_USERNAME_LEN` (39) bytes, that
rejected names fail with `InvalidUsername` (code 11) before auth or writes,
and that no input panics. Seed corpus notes are in
`fuzz/corpus/username_length_charset/NOTES.md` (empty, 39 bytes, 40 bytes,
non-ASCII, malformed charset).

```bash
cargo +nightly fuzz run username_length_charset -- -max_total_time=60
cargo test --test username_case_fold
```

Wave operator risk: an unvalidated username edge could trap a register
entrypoint and stall onboarding; these tests pin the stable rejection path so
operators can retry with a corrected name instead of restarting an indexer.

### 5. Username Case-Folding (Issue #194)

GitHub logins are case-insensitive: `Alice` and `alice` are the same GitHub
account. Before this fix, persistent storage keys were built from the raw
input string, so registering `alice` and later `Alice` created **two
independent records** — a squatter could register a case variant of an
already-registered, already-verified username and siphon future payouts sent
to that variant, since the contract had no way to know the two strings named
the same account.

**The fold.** Every persistent key namespaced by a username —
`(reg, username)`, `(chllng, username)`, `(pend_rev, username)`,
`(lastact, username)`, `(pendrot, username)`, and the flat/chunked enumeration
index — is built from `utils::canonicalize_username`, which ASCII-lowercases
the input (`crate::storage`'s private `canon` helper wraps it at the point
every key is constructed). The fold is byte-wise and ASCII-only: only
`b'A'..=b'Z'` bytes are lowered, so it can never change the byte length of an
already-ASCII-validated username, and it never attempts a Unicode-aware case
fold. `register` already rejects non-ASCII usernames outright
(`is_valid_github_username`), so every key this fold ever runs on is pure
ASCII by construction.

**What this closes.** `Alice`, `ALICE`, and `alice` all resolve to the same
underlying record: registering any case variant of an existing login updates
that same record rather than creating a new one, so the existing
double-auth transfer protection (`old.stellar_address.require_auth()`) applies
to a case-variant "takeover" attempt exactly as it would to a same-case
re-registration. Lookups (`get_address`, `has_record`, `remove`, `verify`,
`revoke_verification`, …) resolve the same way regardless of the casing the
caller passes in.

**Canonical vs raw.** Storage, the enumeration index, and every paginated
export (`get_registered_paginated`, `get_public_paginated`,
`get_all_registered`) all report the **canonical (lowercased)** form of a
username, since that is what the storage key actually is. Domain events
(`RegisteredEvent`, `VerifiedEvent`, …) still carry the **raw** string exactly
as the caller submitted it in that call, for display/audit fidelity —
indexers that need to correlate an event against export/lookup data should
fold the event's username themselves before comparing.

**Explicitly out of scope** (tracked as separate work): Unicode case folding
(`IDNA`/`UTS46`-style normalization) and homoglyph detection (e.g. Cyrillic
`а` vs ASCII `a`) — see **Unicode Rejection Policy** below, which already
rejects all non-ASCII bytes outright, so homoglyph substitution cannot reach
the storage layer in the first place.

### Locale-Independent ASCII-True Folding Algorithm (Issue #766)

#### Threat Analysis & Why This Matters

Unicode case folding and language-locale casing rules vary depending on the host
environment or language settings (`LC_ALL`, `LANG`, OS culture):

- **Turkish & Azeri (`tr_TR`, `az_AZ`)**: Standard Latin uppercase `I` (U+0049) folds
  to small dotless `ı` (U+0131), and small `i` (U+0069) uppercases to capital dotted `İ` (U+0130).
  If a contract or off-chain worker used host locale rules, `ALICE` on a Turkish node
  would fold to `alıce` (byte sequence `[0x61, 0x6C, 0xC4, 0xB1, 0x63, 0x65]`), while on
  an English/invariant node it folds to `alice` (`[0x61, 0x6C, 0x69, 0x63, 0x65]`).
  This divergence would allow an attacker to bypass duplicate checks, create separate
  records on different nodes, or impersonate Wave contributors across off-chain indexers.
- **German Eszett (`ß`)**: In Unicode full case folding, `ß` (U+00DF) expands to two
  characters (`ss`). An attacker could attempt to register `groß` to collide with `gross`.
- **Greek Sigma (`Σ`)**: Capital `Σ` (U+03A3) maps to final small `ς` (U+03C2) or medial
  small `σ` (U+03C3) based on word-position context.
- **Letter-like Symbols**: The Kelvin sign `K` (U+212A) or Latin long s `ſ` (U+017F) fold
  to `k` or `s` under Unicode compatibility folds.

#### The Algorithm

To prevent locale-dependent impersonation and state desynchronization, the contract's
canonicalization in `src/utils.rs::canonicalize_username` implements a strictly
**byte-wise ASCII-true fold**:

$$\text{fold}(b) = \begin{cases} b + 0x20 & \text{if } 0x41 \le b \le 0x5A \ (b'A'..=b'Z') \\ b & \text{otherwise} \end{cases}$$

Every byte outside `[0x41, 0x5A]`—including all ASCII numbers, allowed punctuation
(`-`, `_`), and all non-ASCII bytes ($\ge 0x80$)—is left strictly unmodified.

#### Security Invariants

1. **Host-Environment Invariance**: The algorithm uses no locale tables, no libc calls,
   and no Unicode case-folding libraries. The output is bit-for-bit identical whether
   run in WASM on Soroban validators, in local test harnesses, or across off-chain indexers.
2. **Byte-Length Preservation**: $\text{len}(\text{canonicalize\_username}(s)) \equiv \text{len}(s)$.
   No input byte ever expands (e.g. `ß` never becomes `ss`) or contracts.
3. **Defense-in-Depth Non-ASCII Rejection**: All mutations (`register`, `rename`, `add_reserved`)
   require `is_valid_github_username`, which rejects all non-ASCII bytes ($\ge 0x80$)
   with `ContractError::InvalidUsername`. Thus, non-ASCII characters (`İ`, `ı`, `ß`, `K`, `ſ`)
   can never be registered, stored, or indexed.
4. **Lookup Non-Collision**: Looking up a locale confusable (such as `get_address("alİce")`)
   evaluates byte-for-byte against the stored canonical keys, returning `None` instead of
   colliding with the legitimate ASCII `alice` record.
5. **Idempotence**: $\text{canonicalize\_username}(\text{canonicalize\_username}(s)) == \text{canonicalize\_username}(s)$.

Pinned by `tests/username_case_fold.rs`, `src/utils.rs`, and `tests/homoglyph_corpus.rs`.

**Migration note for a deployment with existing mixed-case keys.** This
contract has not been deployed to mainnet (see **Audit Status** below), so no
runtime migration function ships with this fix. If a future deployment ever
needs to reconcile pre-existing `Alice`/`alice`-style duplicate records, the
recommended procedure is fully off-chain and uses tooling that already
exists:

1. Walk the full registry with `get_registered_paginated` (admin-gated) or
   `get_public_paginated`, paging until `has_more == false`.
2. Group the exported `(github_username, ContributorRecord)` pairs by
   `canonicalize_username`-equivalent key (i.e. ASCII-lowercased) off-chain.
   Any group with more than one entry is a pre-fix duplicate.
3. For each duplicate group, an operator decides the surviving record —
   typically the `verified` one, or the one with the earliest
   `registered_at` if none is verified — following the existing dispute
   process in **Username Squatting Mitigations** above.
4. `remove` every losing entry in the group (admin-authorized; `batch_remove`
   for more than a handful), then confirm via `has_record` that only the
   canonical key remains before re-verifying the survivor if needed.

Because canonicalization happens inside `set_record`/`get_record` themselves,
once a deployment is running this fix a fresh registration can never
recreate a duplicate — the reconciliation above is a one-time cleanup for
data written before the fix, not an ongoing concern.

---

## Input Validation

`register` validates the username **before** `require_auth()` and before any
storage write. The order matters: a malformed call is rejected at the cheapest
point, no signature is spent on it, and no counter or index entry moves.

| Rule | Value |
|------|-------|
| Length | 1 to 39 characters (GitHub's own cap) |
| Allowed characters | `a-z`, `A-Z`, `0-9`, `-`, `_` (ASCII only) |
| First and last character | Must be alphanumeric |
| Consecutive hyphens | Not allowed (`foo--bar` is rejected) |
| Unicode / non-ASCII | Rejected — see **Unicode Rejection Policy** below |

Rejection returns `InvalidUsername` (code 7).

Validation lives in `src/utils.rs` and works entirely on a fixed 64-byte stack
buffer. The contract is `#![no_std]`, so the validation path never allocates
and the copy length is bounded before the copy happens.

Deliberate non-goals:

- **Underscores are accepted** even though GitHub disallows them, so any
  registration made before validation existed stays readable and removable.
  Tightening this later would strand those records.
- **Unicode homoglyph normalization is not attempted on-chain.** Storage keys
  are folded with `canonicalize_username` (ASCII lower-case only), so `Alice`
  and `alice` share a key; a Cyrillic `а` remains a different byte sequence and
  is rejected at registration. Off-chain workflows should use
  `eq_ignore_ascii_case` from `src/utils.rs` for case-insensitive matching —
  it never equates a homoglyph with its ASCII lookalike.
- **No on-chain proof the username exists on GitHub.** Validation checks shape,
  not ownership. Ownership remains the admin verification step.

---

## Unicode Rejection Policy

**GitHub usernames are ASCII-only.** Any username containing a non-ASCII byte —
including multi-byte UTF-8 sequences for accented letters (é, ü, ñ), emoji,
CJK characters, or Cyrillic/Arabic/Hebrew script — is rejected with
`InvalidUsername`.

### Why this matters

Unicode homoglyph attacks are a recognized impersonation vector. An attacker
registers a username that **looks** visually identical to a legitimate user's
name but uses different Unicode codepoints:

- Cyrillic 'а' (U+0430) looks like ASCII 'a' (U+0061)
- Greek 'ο' (U+03BF) looks like ASCII 'o' (U+006F)
- Cyrillic 'с' (U+0441) looks like ASCII 'c' (U+0063)

A username like `аlice` (Cyrillic 'а' + ASCII 'lice') appears indistinguishable
from `alice` in most fonts, but encodes as `[0xD0, 0xB0, 0x6C, 0x69, 0x63, 0x65]`
instead of `[0x61, 0x6C, 0x69, 0x63, 0x65]`. Without byte-level validation,
this becomes a credential spoofing attack.

### How the check works

Validation is byte-wise, not glyph-wise:

1. Every username is copied into a fixed stack buffer (64 bytes).
2. Every byte is checked with `.is_ascii()` (returns false for bytes > 0x7F).
3. Any multi-byte UTF-8 sequence has a leading byte ≥ 0x80, which fails the
   ASCII check and is immediately rejected.

This makes the homoglyph attack impossible: even if the rendered glyphs look
identical, the byte sequences differ and only the ASCII form is accepted.

### Covered cases

The following are all rejected (see comprehensive tests in `src/utils.rs`):

| Category | Example | Codepoint | UTF-8 Encoding |
|----------|---------|-----------|----------------|
| Latin-extended | `café` | U+00E9 é | `[0xC3, 0xA9]` |
| Emoji | `user😀` | U+1F600 | `[0xF0, 0x9F, 0x98, 0x80]` |
| CJK (Chinese/Japanese/Korean) | `中user` | U+4E2D 中 | `[0xE4, 0xB8, 0xAD]` |
| Arabic | `مuser` | U+0645 م | `[0xD9, 0x85]` |
| Hebrew | `אuser` | U+05D0 א | `[0xD7, 0x90]` |
| Cyrillic homoglyph | `аlice` | U+0430 а | `[0xD0, 0xB0]` |
| Greek homoglyph | `bοb` | U+03BF ο | `[0xCF, 0xBF]` |

### Test coverage

`src/utils.rs` includes a dedicated test suite for the Unicode rejection policy
(Wave #69 / Issue #70):

- `test_unicode_latin_extended_rejected`
- `test_unicode_emoji_rejected`
- `test_unicode_cjk_rejected`
- `test_unicode_arabic_and_rtl_rejected`
- `test_unicode_homoglyph_attack_rejected`
- `test_unicode_all_non_ascii_rejected`
- `test_unicode_embedded_at_any_position_rejected`
- `test_raw_high_byte_rejected`
- `test_valid_ascii_still_accepted_after_unicode_hardening`

These tests confirm that every form of non-ASCII input — whether a visually
distinct character like an emoji or a deceptive homoglyph like Cyrillic 'а' —
is caught and rejected, while every valid ASCII username shape remains accepted.

### Extended homoglyph corpus (Issue #299)

Beyond the baseline homoglyph tests in `src/utils.rs`, `tests/homoglyph_corpus.rs`
provides an exhaustive test corpus covering additional confusable attack vectors:

**Comprehensive lookalike coverage:**
- **Cyrillic**: 23 homoglyphs including а, е, о, р, с, х, у (U+0430–U+0443)
- **Greek**: 20 homoglyphs including α, ο, ν, ρ, τ (U+03B1–U+03C7)
- **Latin extended**: 16 diacritic variants (á, é, ñ, ü, ç, etc.)

**Invisible characters:**
- Zero-width joiner (U+200D), zero-width non-joiner (U+200C)
- Zero-width space (U+200B), word joiner (U+2060)
- Soft hyphen (U+00AD), invisible operators (U+2061–U+2063)

**Bidirectional text attacks:**
- Left-to-right / right-to-left marks (U+200E, U+200F)
- Bidi embedding and override controls (U+202A–U+202E)
- Directional isolates (U+2066–U+2069)

**Advanced confusables:**
- Full-width Latin forms (U+FF21�?"U+FF5A, used in Japanese text)
- Mathematical alphanumeric symbols (U+1D400�?"U+1D7FF, bold/italic/script variants)
- Superscripts, subscripts, and modifier letters
- Lookalike digits: fullwidth digits, superscripts/subscripts, Arabic-Indic,
  extended Arabic-Indic, Devanagari, and mathematical digit forms

**Normalization/rejection policy for lookalike digits:** usernames are validated
byte-wise and **no Unicode normalization is performed**. ASCII digits (`0-9`)
remain valid where GitHub username rules allow them; any non-ASCII digit
lookalike is rejected as `InvalidUsername`. This avoids ambiguous canonicalization
and prevents numeric-suffix spoofing (for example `alice1` vs fullwidth `alice１`).

**Documented guarantee:** "We reject all non-ASCII." Every codepoint above U+007F
is blocked before it reaches storage, regardless of how it renders. The corpus
tests validate this property against 100+ known confusable characters and ensure
no bypass path exists at the `register()` entry point.

### Invisible-only and Unicode-whitespace usernames (Issue #980)

`utils::is_empty_or_whitespace` is a byte-wise **ASCII-only** helper: it returns
`true` for empty input or only ASCII whitespace (`space`, `\t`, `\n`, `\r`,
vertical tab, form feed), and `false` for non-ASCII Unicode whitespace,
zero-width characters, and BOM — including NBSP (U+00A0), ideographic space
(U+3000), zero-width space (U+200B), zero-width non-joiner/joiner
(U+200C/U+200D), word joiner (U+2060), and BOM (U+FEFF). Mixed visible and
invisible input is not whitespace-only either.

Username validation is the security boundary for invisible-only names:
`is_valid_github_username` rejects every non-ASCII byte before storage, so names
consisting only of NBSP, ideographic space, zero-width characters, or BOM — or
those characters mixed with visible ASCII — fail with `InvalidUsername` (code
7) and can never reach registration or operator tooling. ASCII whitespace-only
names are rejected too. Tests pinning these cases live in `src/utils.rs`
(`test_is_empty_or_whitespace_*`,
`test_username_validation_rejects_invisible_only_names`) and
`tests/homoglyph_corpus.rs` (`test_invisible_only_usernames_rejected`).

Reproduce: `cargo test --lib utils` and `cargo test --test homoglyph_corpus`.

### Pending reverify username queries (Issue #862)

Wave address-change protections rely on the reverify queue being keyed by the
same canonical form as every other username-keyed lookup. `PENDING_REVERIFY_KEY`
is stored under `(pend_rev, canonicalize_username(username))` (ASCII
lower-case), and the only public query is
`get_pending_reverify(offset, limit) -> Vec<String>` (no auth, works while
paused). Consequences pinned by `tests/homoglyph_corpus.rs`:

- An address change submitted with mixed casing (`Alice` → `ALICE`) appears
  exactly once as canonical `alice`; a case-variant `verify` clears that flag.
- Homoglyph, zero-width joiner, and bidi-override handles are rejected with
  `InvalidUsername` (code 7) before any `pend_rev` key exists, so they cannot
  enter the pending-reverify page or shadow a real account.
- A homoglyph `verify` attempt cannot clear someone else's flag: it returns
  `NotRegistered` (code 4), and `usernames_match` never equates a confusable
  with its ASCII lookalike.

Reproduce: `cargo test --test homoglyph_corpus` (or `make test-homoglyph`).

### Performance

The check adds no allocations and no UTF-8 decoding overhead. It is a
per-byte scan over a stack buffer, the same cost profile as the existing
alphanumeric and hyphen checks.

### Future considerations

- Off-chain tooling (dashboard, indexers) should **canonicalize and validate**
  usernames against the GitHub API before submitting them for registration.
  The on-chain check is a last line of defense, not a substitute for
  pre-submission validation.
- If GitHub's own username policy changes (e.g. to allow certain Unicode
  ranges), this validation will need to be relaxed via a contract upgrade and
  a corresponding audit of the new attack surface.

---

---

## Validating the Rust RPC Client Crate

Every off-chain component that talks to this contract, including the deploy
scripts, the dashboard sync job, and any indexer, reaches the network through an
RPC client crate. That crate sits between operator keys and the network, so it
is in the trust boundary and gets reviewed like contract code.

### Before adding or bumping an RPC client dependency

| Check | How |
|-------|-----|
| Version is pinned exactly | `soroban-client = "=x.y.z"` in `Cargo.toml`, `Cargo.lock` committed for binaries |
| No known advisories | `cargo audit` and `cargo deny check advisories` |
| License is acceptable | `cargo deny check licenses` |
| No unexpected transitive additions | `cargo tree --duplicates` and review the lockfile diff |
| Source is the official crate | Confirm the repository field points at the upstream Stellar org, not a fork |
| Registry integrity | `cargo verify-project`; do not use `[patch]` or git dependencies for release builds |
| Maintenance signal | Recent releases, open advisories, and responsiveness on upstream issues |

A dependency bump that changes the transitive graph needs the lockfile diff in
the PR. Reviewers should be able to see every crate that was added.

### Runtime expectations for any RPC client

- **TLS enforced.** Reject plain `http://` RPC URLs outside of local development.
- **No secret logging.** Secret keys, seed phrases, and signed transaction
  envelopes must never reach logs, error strings, or telemetry.
- **Bounded retries.** Retry with exponential backoff and a hard attempt cap, so
  an outage degrades instead of turning into a self-inflicted flood.
- **Explicit timeouts.** A client with no timeout turns an RPC stall into a hung
  deploy job holding an operator key in memory.
- **Response validation.** Treat RPC responses as untrusted input: check the
  contract ID, network passphrase, and ledger sequence before acting on them.
- **Simulation before submission.** Simulate state-changing calls first so a
  malformed username or an auth failure surfaces without spending fees.

---

## Operational Failure Modes

| Failure | Expected behavior | Operator action |
|---------|-------------------|-----------------|
| Horizon or RPC outage | Client retries with backoff, then fails loudly. Contract state is unaffected: nothing was submitted. | Fail the job, alert, retry later. Never fall back to an unverified RPC endpoint. |
| RPC rate limiting (HTTP 429) | Backoff honors `Retry-After` where present. | Reduce poll frequency, batch reads, or move to a dedicated RPC provider. |
| Invalid env configuration | `scripts/deploy.sh` refuses to run without `ADMIN`. Every `invoke-*` and `bindings` Makefile target refuses to run without `CONTRACT_ID`, and `invoke-init` also requires `ADMIN`. | Fix the value rather than exporting a placeholder. `NETWORK` defaults to `testnet`, so a mainnet job must state `NETWORK=mainnet` explicitly. |
| Auth or permission failure | `require_auth()` panics the invocation and the whole transaction rolls back. Admin-only calls by a non-admin return `NotAuthorized`. | Confirm the signing key matches the registrant or the admin address. |
| Partial write during failure | Not possible. Soroban transactions are atomic, and validation runs before the first write. | None. |
| 100+ contributor scale | `get_all_registered` is a linear full-index scan and grows with registry size. | Prefer event indexing (see [EVENT_INDEXING.md](EVENT_INDEXING.md)) over repeated full exports. Watch the export benchmark in [ABI.md](ABI.md#cost-and-benchmarks) for regressions. |

## Register Budget Guard

Contributor onboarding depends on `register`, so fee spikes or budget
exhaustion are treated as availability risks.

Budget thresholds (current defaults in `Makefile`):

- CPU instructions: `25_000_000` max
- Memory bytes: `300_000` max

The guard measures two inputs:

1. Baseline username (`octocat`)
2. Stressed username (maximum allowed username length)

Run locally:

```bash
make bench-register-budget
```

Override thresholds when updating the baseline:

```bash
make bench-register-budget REGISTER_BUDGET_CPU_MAX=26000000 REGISTER_BUDGET_MEM_MAX=320000
```

Failure output identifies which sample exceeded the budget using
`input=baseline` or `input=max_username_len`.

### Remediation when budget is exceeded

1. Reduce writes in `register` (avoid unnecessary index/counter touches).
2. Keep username handling bounded (`MAX_USERNAME_LEN`) and avoid extra string copying.
3. Re-run `make bench-register-budget` and compare against prior output before
  raising thresholds.
4. If threshold changes are unavoidable, document rationale in PR notes and
  update deployment/operator docs accordingly.

### Environment configuration

Copy `.env.example` and fill every value explicitly. Configuration rules:

- No implicit network default in production scripts. `NETWORK` must be stated.
- `ADMIN` is required for mainnet deploys and is not inferred from the local
  keystore.
- Never commit `.env`. Only `.env.example` is tracked.

---

## Index-Length Invariant

The registry maintains two parallel state values that must always agree:

| State | Storage key | Updated by |
|-------|-------------|------------|
| `COUNT_KEY` — registration counter (`u32`) | instance storage | `register` (increment), `remove` (decrement) |
| `INDEX_KEY` — ordered username vec (`Vec<String>`) | instance storage | `add_to_index` (append), `remove_from_index` (filter) |

**Invariant:** `get_count(env) == get_index(env).len()` at every quiescent point between transactions.

### Why this matters

Both values are read by different callers for different purposes:

- Paginated export endpoints (`get_registered_page`, `get_registered_paginated`, `get_public_paginated`) walk `INDEX_KEY` for the actual usernames but expose `COUNT_KEY` as the `total` field of the response. If they diverge, a client that uses `total` to compute page counts will request the wrong number of pages.
- `get_stats` returns `COUNT_KEY` directly. Monitoring and dashboard tooling that reads `get_stats` to show a contributor count will display a wrong number if the counter has drifted.
- An index longer than the counter indicates **phantom entries** — the index holds usernames that the contract believes do not exist. An index shorter than the counter indicates **invisible entries** — the counter says more contributors exist than are reachable by any export. Both are security-relevant for an audit.

### How the invariant is maintained

`register` and `remove` always update both values in the same transaction:

```
register (new username):
    set_count(get_count + 1)
    add_to_index(username)        ← appends to INDEX_KEY

remove:
    remove_record(username)
    remove_from_index(username)   ← filters INDEX_KEY
    set_count(get_count - 1)
```

Soroban transactions are atomic, so a partial write that updates one side but not the other cannot leave the invariant broken at rest — either both updates land or neither does.

### Test coverage (Issue #59 / Wave #60)

`tests/integration.rs` includes a dedicated invariant test suite:

| Test | What it checks |
|------|----------------|
| `test_index_invariant_holds_on_empty_registry` | Invariant holds at genesis (count=0, index.len()=0) |
| `test_index_invariant_holds_after_single_register` | Invariant holds after the first registration |
| `test_index_invariant_holds_after_register_and_remove` | Invariant holds after removing first, middle, and last entries |
| `test_index_invariant_holds_after_same_address_reregister` | Re-register to same address does not double-increment counter |
| `test_index_invariant_holds_after_address_change_reregister` | Re-register to different address does not alter total |
| `test_index_invariant_holds_at_scale` | Register 10, remove 5 interleaved — check after each removal |
| `test_index_invariant_unchanged_on_failed_remove` | **Failure path**: `remove` on unknown username returns `NotRegistered` and does not mutate state |
| `test_index_invariant_unchanged_on_invalid_register` | **Failure path**: invalid username returns `InvalidUsername` and does not mutate state |
| `test_index_invariant_holds_after_remove_then_reregister` | Remove then re-register restores count=1, index.len()=1 |
| `test_index_invariant_unchanged_by_pause_unpause` | Pause/unpause does not touch count or index |

The helper `storage::index_length_invariant_holds(env)` encodes `get_count == get_index().len()` in one place so every test asserts the same invariant without repeating the definition inline.

### Edge cases

- **Removal of a non-existent username** returns `NotRegistered` before any write, so count and index are never touched on a failed remove.
- **Invalid username on register** is caught before `require_auth` and before any write, so count and index are never touched on a rejected registration.
- **Re-registration** (same username, same or different address) follows the `existing.is_some()` branch in `register`, which does not call `add_to_index` or increment the counter, preserving the invariant.
- **100+ contributors**: both `COUNT_KEY` and `INDEX_KEY` live in instance storage. At very large registry sizes the `get_all_registered` export hits the 100-ledger-entry footprint limit; use paginated endpoints instead, but the invariant is unaffected by which export endpoint is used.

---

## Storage TTL

Persistent entries on Stellar mainnet have a **time-to-live (TTL)**. If entries expire, data may become unavailable until extended.

Operational teams should:

1. Monitor entry TTL via RPC
2. Run periodic TTL extension via Stellar CLI (`stellar contract extend`)
3. Document extension cadence in deployment runbooks

---

## Batch Remove Semantics

The `batch_remove` function provides an efficient way to clean up multiple registrations in one transaction. It introduces specific security considerations:

### 1. Admin-Only Auth
Unlike single `remove`, which allows a registrant to self-remove, `batch_remove` is strictly admin-only. A registrant attempting to remove their own record via `batch_remove` will receive `NotAuthorized`. The `batch_remove` surface is for administrative cleanup, not self-service.

### 2. Partial Failure by Design
A batch call does not revert if a single username fails to be removed (e.g., if it was already removed or was never registered). Instead, the failure is tallied in the returned `BatchSummary`, and the transaction continues. This ensures that one disputed or stale record does not grief an entire cleanup batch. The transaction only aborts if the caller lacks authorization, the contract is paused, or the batch size limit is exceeded.

### 3. Griefing Size Cap
To prevent a malicious or erroneous caller from exhausting the network CPU/memory budget in a single transaction (and causing an out-of-gas panic that masks partial success), `batch_remove` enforces a strict maximum batch size (configured via `BatchConfig`). Submitting a list of usernames larger than this cap immediately reverts the transaction with `InvalidBatchSize`.

---

## Dual-Control `batch_remove` Auth Negative Matrix (Issue #219)

Wave operators must not treat pending reverify flags as removal approvals.
Mixed flagged, verified and unverified registrations remain subject to the same
threshold and distinct-admin execution checks. Rejected or cancelled removals
preserve registry records and reverify flags; successful removal clears only
flags belonging to removed registrations. See the mixed-reverify regression
cases in `tests/batch_remove_dual_control.rs` (Issue #861).

Dashboard operators and auditors need the full failure surface of the dual-control
`batch_remove` entrypoints spelled out. The matrix below covers every unauthorized and
invalid state transition across all six entrypoints. Each cell maps to a test in
`tests/batch_remove_dual_control.rs`.

Cross-reference: [`tests/auth_matrix.csv`](../tests/auth_matrix.csv) (every row is
executed by [`tests/auth_matrix.rs`](../tests/auth_matrix.rs); see
[CONTRIBUTING — Authorization matrix](CONTRIBUTING.md#authorization-matrix)) ·
[ABI reference](ABI.md) · [ADMIN_RUNBOOK.md — Dual-Control batch_remove](ADMIN_RUNBOOK.md)

Auth rules in brief:

```
propose_batch_remove:
  caller == contract admin          →  allowed (subject to pause and pending-proposal checks)
  caller holds Role::Admin          →  NotAuthorized (only the contract admin may propose)
  any other caller                  →  NotAuthorized

execute_batch_remove:
  caller == contract admin OR holds Role::Admin  →  allowed …
  … but caller == proposed_by                    →  NotAuthorized (one signature is never enough)
  no live proposal (or expired)                  →  NoPendingBatchRemove
  any other caller                               →  NotAuthorized

Records stay registered until the second distinct approval succeeds
(`test_dual_control_batch_remove_requires_both_approvals`, Issue #439).

cancel_batch_remove:
  caller == contract admin          →  allowed (works even while paused)
  any other caller                  →  NotAuthorized
  no live proposal                  →  NoPendingBatchRemove

get_pending_batch_remove:           public read — no auth, works while paused

set_batch_remove_threshold:
  caller == contract admin          →  allowed
  any other caller                  →  NotAuthorized

get_batch_remove_threshold:         public read — no auth, works while paused
```

**Proposal expiry (Issue #805).** `BATCH_REMOVE_PROPOSAL_TTL_SECS = 86_400`
(24 h) is checked with `>=`, matching the boundary convention used by upgrade
expiry checks: a proposal is live only while the ledger timestamp is strictly
less than `proposed_at + TTL`. At the exact boundary `execute_batch_remove`
returns `NoPendingBatchRemove` and clears the slot without removing anything;
`propose_batch_remove` may immediately replace an expired slot. Both sides of
the boundary, the over-TTL path, and stale-proposal replacement are asserted in
`tests/batch_remove_dual_control.rs`.

### `propose_batch_remove` — auth matrix

| # | Scenario | Expected error | Code | Test |
|---|----------|----------------|------|------|
| PB1 | Contract admin proposes a batch above threshold | `Ok(())` | — | `test_propose_then_execute_by_a_second_key` |
| PB2 | `Role::Admin` holder (not contract admin) proposes | `NotAuthorized` | 3 | `test_second_proposal_rejected_while_pending` |
| PB3 | Random address proposes | `NotAuthorized` | 3 | `test_random_cannot_propose` |
| PB4 | Contract is paused | `Paused` | 7 | `test_pause_blocks_propose_and_execute_but_not_cancel` |
| PB5 | A proposal is already pending | `BatchRemoveProposalPending` | 55 | `test_second_proposal_rejected_while_pending` |

### `execute_batch_remove` — auth matrix

| # | Scenario | Expected error | Code | Test |
|---|----------|----------------|------|------|
| EB1 | `Role::Admin` holder (not the proposer) executes | `Ok(())` | — | `test_propose_then_execute_by_a_second_key` |
| EB2 | Contract admin executes their own proposal | `NotAuthorized` | 3 | `test_execute_by_same_proposer_rejected` |
| EB3 | Random address (no admin role) executes | `NotAuthorized` | 3 | `test_execute_by_non_admin_rejected` |
| EB4 | Contract is paused | `Paused` | 7 | `test_pause_blocks_propose_and_execute_but_not_cancel` |
| EB5 | No proposal is pending | `NoPendingBatchRemove` | 56 | `test_execute_with_no_pending_proposal_fails` |
| EB6 | Proposal TTL has elapsed (24 h) | `NoPendingBatchRemove` | 56 | `test_execute_after_proposal_ttl_elapsed_rejected` |
| EB7 | One approver only: records still present; second distinct key completes removal | `Ok(BatchSummary)` after two keys | — | `test_dual_control_batch_remove_requires_both_approvals` |

### `cancel_batch_remove` — auth matrix

| # | Scenario | Expected error | Code | Test |
|---|----------|----------------|------|------|
| CB1 | Contract admin cancels a live proposal | `Ok(())` | — | `test_cancel_clears_proposal_and_allows_a_new_one` |
| CB2 | Random address tries to cancel | `NotAuthorized` | 3 | `test_cancel_by_non_admin_or_without_proposal_fails` |
| CB3 | No proposal is pending | `NoPendingBatchRemove` | 56 | `test_cancel_by_non_admin_or_without_proposal_fails` |
| CB4 | Contract is paused (cancel still works) | `Ok(())` | — | `test_pause_blocks_propose_and_execute_but_not_cancel` |

### `set_batch_remove_threshold` — auth matrix

| # | Scenario | Expected error | Code | Test |
|---|----------|----------------|------|------|
| ST1 | Contract admin sets threshold | `Ok(())` | — | `test_threshold_above_forces_the_propose_path` |
| ST2 | Random address sets threshold | `NotAuthorized` | 3 | `test_auth_matrix_set_batch_remove_threshold_random` |

### Public reads — `get_pending_batch_remove` and `get_batch_remove_threshold`

Both functions are read-only, require no authorization, and remain accessible while
the contract is paused. `get_pending_batch_remove` returns `None` when nothing is
pending or after a proposal has expired, regardless of caller identity.

---

## Verify and Revoke_Verification Auth Negative Matrix

Dashboard operators and auditors need the full failure surface of `verify` and `revoke_verification` spelled out.
The matrix below covers every unauthorized and invalid state transition.  Each cell maps to an automated
unit test in `src/lib.rs` (search for `#114`).

Cross-reference: [remove auth negative matrix](#remove-auth-negative-matrix) (Issue #113) · [ABI reference](ABI.md#verifycaller-address-github_username-string---resultcontracterror)

### `verify` — negative matrix

| # | Scenario | Expected error | Code | Test |
|---|----------|---------------|------|------|
| V1 | Contract not yet initialized | `NotInitialized` | 2 | `test_verify_negative_not_initialized` |
| V2 | Username not registered | `NotRegistered` | 4 | `test_verify_negative_username_not_registered` |
| V3 | Username already verified (double-verify) | `AlreadyVerified` | 5 | `test_verify_negative_already_verified` |
| V4 | Caller has no role | `NotAuthorized` | 3 | `test_verify_negative_no_role_caller` |
| V5 | `Role::Upgrader` holder | `NotAuthorized` | 3 | `test_verify_negative_upgrader_cannot_verify` |
| V6 | **Admin caller** _(happy path)_ | `Ok(())` | — | `test_verify_positive_admin_can_verify` |
| V7 | **`Role::Verifier` holder** _(happy path)_ | `Ok(())` | — | `test_verify_positive_verifier_role_can_verify` |
| V8 | Contract is paused | `Paused` | 7 | `test_verify_negative_paused` |

### `revoke_verification` — negative matrix

| # | Scenario | Expected error | Code | Test |
|---|----------|---------------|------|------|
| R1 | Contract not yet initialized | `NotInitialized` | 2 | `test_revoke_negative_not_initialized` |
| R2 | Username not registered | `NotRegistered` | 4 | `test_revoke_negative_username_not_registered` |
| R3 | Record not yet verified | `NotVerified` | 6 | `test_revoke_negative_not_verified` |
| R4 | Caller has no role | `NotAuthorized` | 3 | `test_revoke_negative_no_role_caller` |
| R5 | `Role::Upgrader` holder | `NotAuthorized` | 3 | `test_revoke_negative_upgrader_cannot_revoke` |
| R6 | **Admin caller** _(happy path)_ | `Ok(())` | — | `test_revoke_positive_admin_can_revoke` |
| R7 | **`Role::Revoker` holder** _(happy path)_ | `Ok(())` | — | `test_revoke_positive_revoker_role_can_revoke` |
| R8 | `Role::Verifier` holder | `NotAuthorized` | 3 | `test_revoke_negative_verifier_cannot_revoke` |
| R9 | Contract is paused | `Paused` | 7 | `test_revoke_negative_paused` |

### Auth rules for `verify` and `revoke_verification`

```
For verify:
caller == admin                   →  allowed
caller has Role::Verifier         →  allowed
caller has Role::Revoker          →  NotAuthorized (code 3)

For revoke_verification:
caller == admin                   →  allowed
caller has Role::Revoker          →  allowed
caller has Role::Verifier         →  NotAuthorized (code 3)

caller has Role::Upgrader         →  NotAuthorized (code 3)
caller has no role                →  NotAuthorized (code 3)
```

Both functions require a `caller: Address` argument so the contract can call
`caller.require_auth()` and enforce the role check in a single auditable step.
Only the admin, an address granted `Role::Verifier` (for verification), or an address granted `Role::Revoker` (for revocation) may call these functions.


The `verify` function additionally guards against illegal state transitions:
- Verifying an unregistered username → `NotRegistered` (code 4)
- Re-verifying an already-verified username → `AlreadyVerified` (code 5)

### Address binding on verification (Issue #634)

Verification is an attestation about the **stored** `ContributorRecord.stellar_address`
for a GitHub username. The contract never takes a caller-supplied address to
attach to a successful verify:

| Path | Bound identity | Mismatch behaviour |
|------|----------------|--------------------|
| `verify` / `batch_verify` | Record's current `stellar_address` | Caller must be admin or an active Verifier (`NotAuthorized` otherwise). A record bound to the zero/burn address is rejected (`ZeroAddress`) / counted as a **failed** batch item and never increments success counters or emits `VerifiedEvent`. Events and audit rows always copy the stored address. |
| `verify_with_oracle_proof` | Record's current `stellar_address` **and** the oracle proof's canonical message `trustbridge-ownership-v1:<contract_id>:<network_id_hex>:<github_username>:<stellar_address>:<expires_at>` | The record owner must `require_auth`. A proof for a different address, network, or contract deployment returns `AddressMismatch` (code 62) **before** verification state, counters, or success events are written. A valid signature cannot skip this comparison. |

**Pending address rotation.** Until `execute_address_rotation` runs, the bound
address remains the current `stellar_address`. The pending `new_address` is not
used for verification, events, or oracle-message checks. After execution the
record is unverified and bound to the new address (existing rotation rules).

**Zero address.** `register` / `register_sponsored` / `request_address_rotation`
already reject the burn address. `verify` and `batch_verify` still refuse a
zero-bound record if one is present (for example after a storage repair).

The `revoke_verification` function guards:
- Revoking from an unregistered username → `NotRegistered` (code 4)
- Revoking from a username that was never verified → `NotVerified` (code 6)

---

## Verifier Rate Limiting (Issue #292)

### Threat

A Verifier or Revoker key — legitimately issued, or compromised — can call
`verify`, `revoke_verification`, and `batch_verify` as fast as it can submit
transactions. During a Wave this bloats the contract event stream and consumes
instruction budget for every other caller. Before this control, `pause` was the
only brake, and `batch_verify` made the problem *worse* because one call could
touch up to `MAX_WRITE_BATCH` records.

### Control

An on-chain counter caps the number of **verify/revoke units** a single
non-admin actor may spend per ledger:

| Path | Units charged |
|------|---------------|
| `verify` | 1 (charged after auth, before any state read — junk usernames still count) |
| `revoke_verification` | 1 |
| `batch_verify` | `usernames.len()` — the **requested** size, before dedup/skip, charged atomically |

- **Key:** `(Symbol("vfyrate"), actor_address)` in persistent storage, value
  `(ledger_seq, units_spent)`.
- **Ledger rollover:** the first call in a new ledger observes a stale
  `ledger_seq` and resets `units_spent` to 0. There is no cross-ledger carry and
  no unbounded growth — a single entry per actor, overwritten in place.
- **Exceed → reject whole, write nothing:** the charge is computed before the
  write; if it would push this ledger's spend past the cap, the call returns
  `VerifyRateLimited` (code 30) having mutated no state (no record, no counter,
  no event).
- **Configurable:** `set_verify_limit(limit)` (admin-only). `limit == 0`
  disables the check. With no configured value the contract uses
  `DEFAULT_VERIFIES_PER_LEDGER` (20). `get_verify_limit()` is a public read.

### Admin bypass (documented and intentional)

The **admin is never rate-limited.** Callers check `is_admin_caller` first and
the admin path never reaches `charge_verify_rate`. Incident response — mass
revoke after a detected fraud, mass verify to clear a backlog — must not be
throttled by the same mechanism that throttles a griefer. An admin key is
already the maximum-trust key in the system; adding a rate limit to it would
only create a denial-of-service against recovery.

### Not covered

- **Reads are never rate-limited.** Only the mutating verify/revoke paths carry
  the counter.
- Off-chain / RPC-level rate limiting is out of scope for the contract.

## Verifier Allowlist Management (Issue #293 / #638)

The campaign verifier allowlist is managed **exclusively through the public
entrypoints `add_verifier` and `remove_verifier`** (admin-only). The
`set_verifier_allowlist` helper in `src/storage.rs` is an **internal
implementation detail** — it is not exported from `src/lib.rs`, has no
on-chain entrypoint, and cannot be invoked by any caller. There is
correspondingly no row for it in `tests/auth_matrix.csv`; the matrix
covers only the public surface (`add_verifier`, `remove_verifier`).

State-changing allowlist surface, all admin-gated:

| Entrypoint | Purpose | Key errors |
|---|---|---|
| `add_verifier(verifier, expires_at)` | Add or refresh an entry; also grants `Role::Verifier` | `VerifierExpiryInPast` (33), `VerifierAllowlistFull` (31) |
| `remove_verifier(verifier)` | Drop an entry; also revokes `Role::Verifier` | `VerifierNotAllowlisted` (32) |
| `prune_expired_verifiers()` | Drop expired entries (permissionless) | — |

Read-only surface (no auth): `get_verifiers()`, `is_active_verifier(addr)`,
`verifier_slots_remaining()`.

Semantics (full detail in `docs/ABI.md`):

- At most `MAX_VERIFIERS` (10) concurrently active members; expired entries
  are pruned before the cap check, so a lapsed member never blocks a new one.
- `expires_at` is a ledger timestamp; `0` means no expiry. A non-zero value
  must be strictly in the future.
- Once the allowlist has been populated at least once, `verify` /
  `batch_verify` require the caller to be an *active* allowlist member — a
  bare `set_role(Verifier)` grant is no longer sufficient.

Integration coverage for the public surface lives in `tests/integration.rs`
(`test_verifier_allowlist_public_api_round_trip`,
`test_remove_verifier_not_listed_returns_stable_code`,
`test_add_verifier_expiry_in_past_returns_stable_code`,
`test_add_verifier_cap_returns_stable_code`,
`test_verifier_allowlist_expiry_blocks_and_prunes`).

---

## Oracle-Signed Proof Interface (Signature Check)

`verify()` and `revoke_verification()` are, today, "admin said so": the admin
or a `Role::Verifier` holder calls `verify`, and the contract trusts that they
checked GitHub ownership off-chain. There are no proof bytes anywhere in that
path. (This is distinct from the attestation-hash flow in
[Two-step WASM upgrade](#two-step-wasm-upgrade-issue-198), which binds a WASM
hash for upgrades, not an identity claim.)

`src/oracle_proof.rs` adds the missing signature-check primitive:

- `set_oracle_allowlist(env, admin, pubkeys)` — admin-gated; replaces the set
  of Ed25519 public keys whose signatures are accepted and emits
  `OracleAllowlistRotatedEvent` (`admin` topic, `previous_count`, `new_count`,
  `timestamp`) so indexers and Wave verifiers can audit every allowlist rotation.
- `get_oracle_allowlist(env)` — public read of the current allowlist.
- `OracleProof { oracle_pubkey, message, signature, expires_at }` — a signed
  attestation from an off-chain oracle.
- `verify_with_proof(env, proof)` — checks, in order: the proof is
  structurally well-formed (`OracleProofBadLayout`, 58: empty `message` or
  all-zero `signature`), the signing key is on the allowlist
  (`OracleProofNotAllowlisted`, 59, including an empty allowlist), the proof
  has not expired (`OracleProofExpired`, 60; `expires_at == 0` disables the
  check — production callers should always set a real value), the signature
  has a canonical Ed25519 scalar encoding (`S < L`; noncanonical/high-S
  presentations return `OracleProofBadSignature`, 61), and finally that
  `signature` is a valid Ed25519 signature over `message` under
  `oracle_pubkey`.

`verify_with_oracle_proof` additionally requires `proof.message` to be the
canonical ownership message for the **record's** `stellar_address` and the
executing deployment:
`trustbridge-ownership-v1:<contract_id>:<network_id_hex>:<github_username>:<stellar_address>:<expires_at>`.
The contract address, Stellar address, and network id are bound as text, and the network id
is the 64-character lowercase SHA-256 hex of the ledger network passphrase.
Changing the network or contract deployment invalidates the proof and returns
`AddressMismatch` (62) before verification state is updated.

**Clock skew (Issue #854).** Ledger time is authoritative. A non-zero signed
expiry allows a fixed 30-second post-expiry grace, inclusive; 31 seconds
or more returns `OracleProofExpired` (60). No separate future-expiry cap
or issued-at field is introduced. The comparison uses saturating subtraction
and does not alter the signed expiry, message binding, allowlist, signature
or owner authorization checks. Zero retains the legacy no-expiry behavior;
production oracles should issue short-lived non-zero expiries, synchronize
their clocks, and obtain a fresh signed proof if the grace is exhausted.
The grace extends the usable replay window by at most 30 seconds; it is
not a substitute for signature or owner authentication. Failed verification
does not update registry state.

Run `cargo test --lib oracle_proof` and
`cargo test --test oracle_proof_clock_skew` for the boundary checks.

**Invalid proof fails.** Each rejection above returns its own `Err` code. An
allowlisted key with a canonically encoded signature that does not verify
traps the host invocation (`Error(Crypto, InvalidInput)`) instead of
returning `Err` — `soroban_sdk`'s `Env::crypto().ed25519_verify` has no
non-panicking form, so this fails the exact same way an invalid
`require_auth()` signature already does everywhere else in this contract.
Tests in `src/oracle_proof.rs` cover every path with a fixed test keypair
(`valid_allowlisted_proof_passes`, `bad_layout_is_rejected_with_layout_code`,
`non_allowlisted_key_is_rejected`, `expired_proof_is_rejected`,
`bad_signature_is_rejected_with_signature_code`,
`wellformed_invalid_signature_traps`); run them with
`cargo test oracle_proof`.

**This is a signature-check interface, not GitHub verification.** The
contract has no way to talk to the GitHub API and this change does not give
it one — see **Out of Scope** above, which still applies unchanged. How the
oracle confirms ownership before signing is an off-chain contract between the
oracle operator and the admin who allowlists its key.

**Explicitly out of scope:**

- Accepting oracle proofs in `batch_verify()`.
- Running a production GitHub oracle service that produces these proofs.

---

## Cross-Contract `register` Is Denied (No Nonce)

`register()` carries no replay nonce. That is only a gap if a sibling
contract can call `register` cross-contract (C2C) on a caller's behalf —
without a nonce, a captured call could be replayed. Today that path does not
exist, deliberately:

- `register` requires `stellar_address.require_auth()`.
- A cross-contract invocation runs in the **calling** contract's
  authorization context (the same rule documented above for the admin export
  functions in [Cross-Contract Callers and Admin Exports](#cross-contract-callers-and-admin-exports)).
  A calling contract cannot produce a signature for an address it does not
  control, so it cannot satisfy `stellar_address.require_auth()` for anyone
  but itself.
- A relayed C2C `register` therefore fails closed at the host authorization
  layer — the invocation aborts before any state read or write.

This is enforced by test, not left as a comment:
`tests/cross_contract_register_deny.rs::cross_contract_register_on_behalf_of_another_address_is_denied`
(expects a panic — missing auth), `::cross_contract_auth_spoof_payload_matrix_is_deterministically_denied`
for a deterministic 32-payload caller/target matrix, and
`::malformed_oversized_and_paused_register_leave_no_partial_state` for malformed,
oversized-fallback, and pause guards. `direct_register_by_the_address_owner_still_works`
is the positive control proving the same call path succeeds for a real,
self-signing registrant.

### Spoof threat and reason codes

A hostile sibling contract may vary usernames, target addresses, fallback
address lists, or caller identity, but it cannot turn a crafted argument into
an authorization grant. The host authorization context belongs to the invoking
contract and does not contain a signature for an arbitrary `stellar_address`.
Consequently, crafted C2C relays fail before `register` changes storage. A
`#[should_panic]` auth denial is the host-level result; contract-side rejection
reason codes remain unchanged: `InvalidUsername` (11) for malformed/empty or
oversized names, `FallbackListFull` (46) for more than five fallback addresses,
and `Paused` (7) for paused/freeze guards. `ZeroAddress` (16) remains a
fail-before-write guard for the burn-address form of spoofing.

Operators should treat a successful C2C `register` from an untrusted sibling
as a protocol regression, not as an expected fallback. There is no trusted
contract allowlist and no nonce today because C2C registration is intentionally
absent. Keep it absent unless replay protection is added atomically.

**ABI statement:** `register` is not part of the cross-contract read surface
documented in [ABI.md § Cross-Contract Read Interface](ABI.md#cross-contract-read-interface)
and must not be added to it without also adding a replay nonce. Per this
project's "don't half-open C2C" policy, no C2C registration surface is
introduced here — this section documents and tests the current, intentional
denial only. If C2C `register` is ever built, it must ship a nonce (or
equivalent replay protection) in the same change, not after.

---

## Multisig upgrade attestation gate (Issue #851)

When `set_attestation_required(admin, true)` is configured, the attestation
gate covers **both** multisig paths:

- `propose_multisig_upgrade`: fails with `AttestationRequired` (code from
  `ContractError`) before allocating a proposal ID or writing instance state.
  A missing attestation therefore cannot leave a live proposal.
- `execute_upgrade`: still enforces the same gate through
  `staged_wasm::require_staged_wasm_consistent`, so clearing or letting the
  attestation expire after proposing blocks execution.

Authorization is checked first: an unauthorized caller receives
`NotAuthorized`, not the attestation error. With a valid, unexpired
attestation, the unchanged happy path (propose → approve → delay → execute)
applies. No new inputs, env vars, or reason codes are introduced.

Automated proof: `cargo test --test multisig_upgrade` covers propose with no
attestation, propose with an expired attestation, unauthorized propose while
the gate is on, and execute after the attestation is cleared.

## Responsible Disclosure

If you discover a security vulnerability:

1. **Do not** open a public GitHub issue
2. Email the maintainers or use GitHub Security Advisories on the repository
3. Include steps to reproduce, impact assessment, and suggested fix if available

We aim to acknowledge reports within 72 hours.

---

## Futurenet Deploy Smoke Workflow

Wave #39: before an audit or a testnet/mainnet promotion, validate a fresh
deploy against Futurenet to catch threat-model regressions early (e.g. an
`initialize` gate that silently no-ops, or a lookup that leaks state before
verification).

1. Deploy to Futurenet: `ADMIN=G... ./scripts/futurenet_smoke_test.sh`
2. Confirm `get_stats` reports `{total: 0, verified: 0}` on the fresh instance
   — a nonzero result means the deploy reused stale storage.
3. Confirm `has_record` returns `false` for an unregistered username — this
   guards the "no on-chain proof of GitHub ownership" boundary called out
   above by verifying reads don't fabricate positive results.
4. Re-run after any change to `initialize`, `register`, or storage key
   layout, since those are the surfaces the threat model above depends on.

The script is a deploy sanity check, not a substitute for `cargo test`
(see `src/lib.rs` and `tests/integration.rs` for functional coverage).

---

## Verify and Revoke Verification CLI Usage

The `verify` and `revoke_verification` functions are admin-only in the CLI documentation. The authoritative examples below use `--source = admin`. A non-admin caller (including a registrant) receives `NotAuthorized` and the transaction reverts.

### Authoritative examples (admin path)

```bash
# Verify a contributor (admin must sign)
stellar contract invoke --id $ID --source admin --network testnet --send=yes \
  -- verify --caller G... --github-username octocat

# Revoke verification (admin must sign)
stellar contract invoke --id $ID --source admin --network testnet --send=yes \
  -- revoke_verification --caller G... --github-username octocat
```

### Unauthorized failure (non-admin)

If a non-admin address attempts either call, the transaction fails with `NotAuthorized`:

```bash
# This will fail — registrant cannot self-verify
stellar contract invoke --id $ID --source registrant --network testnet --send=yes \
  -- verify --caller G... --github-username octocat
# Error: NotAuthorized (code 3)
```

Do not construct CLI examples that imply a registrant can self-verify. The contract rejects such calls at the auth layer.

---

## Verifier / Revoker Role Separation (Issue #212)

Prior to this change, `Role::Verifier` could both `verify` and
`revoke_verification`. A single compromised key could therefore silently strip
payout eligibility from any contributor.

`Role::Verifier` — may only call `verify`.  
`Role::Revoker` — may only call `revoke_verification`.  
`Admin` — can still do both.

**Migration for live deployments:** Existing `Role::Verifier` holders keep their
verify permission unchanged. If an operator previously relied on a Verifier to
also revoke, assign that address `Role::Revoker` via `set_role`.

---

## Challenge-Period Flow (Issue #214)

Admin force-remove was previously instant and irreversible. A legitimate
registrant could lose their name with no recourse.

`start_challenge(caller, github_username)` places the name in a locked state for
`DEFAULT_CHALLENGE_DELAY_SECS` (48 hours). During this window:

- Re-registration by anyone other than the current owner is blocked.
- The current registrant may still `remove` their own record, which clears the
  challenge atomically — they proved ownership by signing.
- `complete_challenge` is gated behind the delay. Calling it before `resolve_after`
  returns `ChallengeNotResolvable`.

After the delay, the admin calls `complete_challenge`, which removes the record
and emits both `RemovedEvent` and `ChallengeCompletedEvent`.

`cancel_challenge` is the escape hatch: if the registrant proves ownership off-chain
during the window, the admin cancels the challenge and the registration is preserved.

The full lifecycle — happy path, cancel path, `ChallengeAlreadyActive`,
`ChallengeNotResolvable`, `NoChallengeActive`, `NotAuthorized`, `Paused`, and the
count invariants across all four entry points — is enforced by tests, not left as a
comment: `tests/challenge.rs`.

---

## Address Rotation Delay (Issue #234)

`register` accepts an address change when both the outgoing and incoming
addresses sign. Dual auth proves both keys were available *at that moment* — it
does not prove the holder intended the change. An attacker who phishes a
GitHub session and a wallet signature together holds both keys at once, and the
swap lands instantly, redirecting every future payout before the real holder
sees anything.

The delay window closes that. With `set_rotation_delay(seconds)` armed:

| Step | Entry point | Effect |
|---|---|---|
| Request | `request_address_rotation(username, new_address)` | Records the pending address, emits `RotationRequestedEvent`. **Nothing moves.** |
| Wait | — | `executable_at = requested_at + delay` |
| Execute | `execute_address_rotation(username)` | Applies the change, emits `RotationExecutedEvent` |
| Stop | `cancel_address_rotation(caller, username)` | Holder or admin cancels, emits `RotationCancelledEvent` |

Both addresses still `require_auth` on the request, exactly as before. What
changes is that the authorisation buys a *queued* rotation rather than an
immediate one, and the queue is visible: the request event gives indexers and
the holder a window to notice a rotation nobody asked for, and
`cancel_address_rotation` is how they stop it.

While a rotation is pending:

- **Reads return the current address.** `get_address`, `has_record`, and
  `get_record_proof` all keep reporting the outgoing address until the rotation
  executes. A pending rotation is a proposal, not a fact.
- `get_pending_rotation(username)` exposes the queued address and its
  `executable_at`, and works while paused so a holder can always see what is
  queued against their name.
- `verify` still operates on the record as it stands, against the current
  address.
- `register` refuses a direct address change with `RotationRequired`, so the
  window cannot be stepped around.
- A second request is refused with `RotationPending`; cancel first.
- A rotation cannot be requested while a challenge is open on the username —
  a challenge is an unresolved question about ownership, and queuing a rotation
  underneath it would let the answer change mid-flight.

Executing a rotation clears the verified flag and marks the username pending
re-verify, the same policy a direct address change already applied: the
verification vouched for the address, and the address has changed.

**The delay defaults to 0, which disables all of the above** and preserves the
direct dual-auth swap. This matches the existing `set_cooldown` convention.
Operators handling real payouts should set it — 24h (`86400`) gives a holder a
day to notice and cancel.

---

## Pending-reverify page authorization (Issue #846)

`get_pending_reverify(offset, limit)` is a **read-only, unauthenticated**
entrypoint: no signer is required from admin, verifier, registrant, or anonymous
callers. The page contains only canonical usernames already present in the
public registry index — no addresses or private metadata — so there is no
privilege boundary to enforce here. It remains available while paused/frozen so
operators can keep reconciling Wave address-change work during an upgrade
window.

The auth expectations are encoded as CSV rows in `tests/auth_matrix.csv` (the
scanner checks every signer class) and covered by dedicated tests in
`tests/auth_matrix.rs`: the happy path lists flagged names with no auth, while
`limit > MAX_PAGE_LIMIT` returns `InvalidBatchSize` (code 14) and an
uninitialized contract returns `NotInitialized` (code 1). Both failures occur
before any storage write.

## Read-only entry points need no auth (Issue #1085)

The GitHub Action and the dashboard call every public read with **no signer**.
A read that accidentally grows a `require_auth` would fail closed for every org
at once and stop payouts, without failing any test of the mutating paths. The
auth matrix therefore has a second guard alongside "every `require_auth`
entrypoint has a row":

- Every `#[contractimpl]` function documented as "Read-only; no auth required"
  (or "Read-only, no auth required") must have a `<name>,random,` row in
  `tests/auth_matrix.csv` expecting `Ok`
  (`every_read_only_entrypoint_has_a_random_ok_row`). A row that expects an
  error, or that only signs as a privileged actor, does not count.
- The same guard fails if the body of a documented read calls `require_auth`.
- `read_only_entrypoints_succeed_with_no_signer` replays each documented read
  with no signer at all (`mock_auths(&[])`), so a `caller.require_auth()` on an
  address argument cannot hide behind a signing `random` row.

When adding a public getter documented as read-only, add a
`<name>,random,` row and a dispatcher arm in `plan()`; when a read genuinely
needs auth, change its doc comment and add the auth rows instead.

```bash
cargo test --test auth_matrix
```

## On-Chain Audit Logging

The contract records structured `AuditLogEntry` values into instance storage on
state mutations. Issue #397 widened the coverage: the event type used to
collapse several distinct admin actions into one `ADMIN_ACTION`, and three of
them were not recorded at all.

### Event types

| Code | `as_str()` | Written by |
|------|------------|------------|
| 1 | `CONTRACT_INITIALIZED` | `initialize` |
| 2 | `USER_REGISTERED` | `register`, `batch_register` |
| 3 | `USER_REMOVED` | `remove`, `batch_remove` |
| 4 | `USER_VERIFIED` | `verify`, `batch_verify` |
| 5 | `ADMIN_ACTION` | `config_verification` and other admin config changes |
| 6 | `UNAUTHORIZED_ATTEMPT` | rejected authorization checks |
| 7 | `DATA_EXPORTED` | `export_registry` |
| 8 | `VERIFICATION_REVOKED` | `revoke_verification` |
| 9 | `USER_RENAMED` | `rename` |
| 10 | `CONTRACT_PAUSED` | `pause`, `emergency_pause`, `set_paused(true)` |
| 11 | `CONTRACT_UNPAUSED` | `unpause`, `clear_emergency_pause`, `set_paused(false)` |
| 12 | `ROLE_CHANGED` | `set_role`, `activate_role` |
| 13 | `CONTRACT_UPGRADED` | `upgrade`, `execute_upgrade` (multisig path) |
| 14 | `AUDIT_CONFIG_CHANGED` | `set_audit_config` |

`AdminAction` entries are also written for the multisig upgrade governance
paths: `set_upgrade_threshold`, `propose_multisig_upgrade`,
`approve_upgrade`, and `cancel_upgrade_proposal` each record an
`AuditEventType::AdminAction` entry with a `details` field naming the
function, so an audit reader can distinguish governance configuration from
other admin actions. `execute_upgrade` records `ContractUpgraded` (code 13)
because the WASM was actually swapped, matching the single-admin `upgrade`
path for indexer consistency.

Codes and strings are **append-only**, for the same reason `ContractError`'s
are: an indexer stores them, so renumbering or renaming silently re-labels
history it has already written.

Three of these fixed real gaps rather than just relabelling:

- `revoke_verification` wrote **no** audit entry. The contract event existed,
  but events are not retained on-chain, so losing verification left nothing a
  reader querying the contract could see.
- `upgrade` wrote none either — the single entry that matters most, since an
  upgrade replaces the code every other entry was produced by.
- `rename` wrote `USER_REGISTERED`, so a rename read back as a new
  registration: registrations were double-counted and renames were invisible.
  It now records the new name in `target_username` and the old one in
  `details`, so the entry is findable from the name the record used to have.

`CONTRACT_PAUSED` / `CONTRACT_UNPAUSED` replace `ADMIN_ACTION` on the whole
pause family. Direction matters more than the fact an admin acted: an auditor
reading `ADMIN_ACTION` had to correlate with the preceding entry to learn
whether the contract had gone down or come back up.

### What IS an On-Chain Audit Log

- **Structured compliance record**: an entry persisted in instance storage with
  event type, timestamp, actor address, target username/address, and details.
- **Operator query surface**: readable on-chain via `get_audit_logs()` and
  `get_audit_stats()`.
- **Bounded ring buffer**: capped at `MAX_AUDIT_LOG_ENTRIES` (100) per contract
  instance to stay inside Soroban's memory and footprint budget. `push_audit_entry`
  evicts the oldest entry when full, so the new event types above cannot grow
  storage — they change which entries are written, not how many are retained.

### What IS NOT an On-Chain Audit Log

- **A replacement for domain events**: entries complement `RegisteredEvent`,
  `VerifiedEvent`, `RemovedEvent` and friends. Off-chain indexers still consume
  the event stream.
- **An unbounded historical store**: with a 100-entry cap, long-term history is
  the indexer's job. On a busy contract the on-chain log is a recent window,
  not an archive — do not design a compliance process that assumes otherwise.

---

## Unauthorized Attempt Logging (Issue #412)

Every role-gated entry point that returns `ContractError::NotAuthorized` now
calls the internal `record_unauthorized_attempt` helper before returning.  This
appends an `AuditEventType::UnauthorizedAttempt` (code 6) entry to the audit
log, recording the actor address and the name of the operation they attempted.

### Why this matters

Forensics needs a structured, queryable record of probing activity that
**never** resulted in a successful state mutation.  Without these entries the
audit log only tells an operator what succeeded — a gap that makes it
impossible to detect a credential-stuffing campaign or a compromised key that
is being tested before it is used.

### Design choices

| Property | Decision |
|---|---|
| **Gated on `AuditConfig.log_unauthorized`** | Operators can suppress entries during a spam campaign without redeploying. **Observed behaviour (Issue #812):** `record_unauthorized_attempt` returns before `push_audit_entry`, so with `log_unauthorized = false` neither the log entry nor `AuditStats.unauthorized_attempts` grows. Earlier docs stated the counter still increments; that discrepancy is surfaced separately rather than silently changed here. |
| **Uses the pre-call config** | An attacker calling `set_audit_config` to disable logging would itself require admin auth; the very failure to pass that check is logged under the current config before the call returns. |
| **Non-recursive** | `record_unauthorized_attempt` calls `push_audit_entry` directly — no auth check, no re-entry into any role-gated path. |
| **No reentrant loop** | The helper reads config and appends; it cannot trigger another auth check. |
| **Storage spam guard** | The ring buffer evicts the oldest entry when full (cap = 100). A bot flooding `emergency_pause` or `verify` cannot grow storage beyond that bound. |

### Covered entry points

All public entry points that return `NotAuthorized` are covered:

`emergency_pause`, `stage_wasm`, `clear_staged`, `set_upgrade_threshold`,
`set_attestation_required`, `propose_multisig_upgrade`, `approve_upgrade`, `execute_upgrade`,
`cancel_upgrade_proposal`, `config_verification`, `set_audit_config`,
`batch_remove`, `propose_batch_remove`, `execute_batch_remove`,
`cancel_batch_remove`, `verify`, `revoke_verification`,
`start_challenge`, `cancel_challenge`, `complete_challenge`,
`cancel_address_rotation`, `set_bot_status`, `remove`, `rename`.

The private `require_remove_auth` helper (used by `remove` and `rename`) has
no `&Env`, so logging is done at the call site rather than inside the helper.
Admin-gated functions that call `admin.require_auth()` directly (e.g. `pause`,
`set_role`, `upgrade`, `repair_index`) do not need this hook because Soroban's
own `require_auth` traps the transaction if the signature is missing — there is
no `NotAuthorized` error path in those functions. `repair_index` therefore has
**no on-chain audit signal** for a non-admin or unsigned attempt; operators must
rely on the host-level auth failure and their transaction logs. This is
pinned by `tests/repair_index.rs` (Issue #801).

`clear_staged` follows the same role-gated pattern as `stage_wasm` (Issue
#812): a non-admin caller — including a `Role::Upgrader` holder — receives
`NotAuthorized`, and `record_unauthorized_attempt` appends an
`UnauthorizedAttempt` entry with `details = "clear_staged"` when
`log_unauthorized` is true. The staged slot is never cleared on that path.

### Reading the log

```bash
stellar contract invoke --id $CONTRACT_ID --network testnet \
  -- get_audit_stats
# Look at unauthorized_attempts field

stellar contract invoke --id $CONTRACT_ID --network testnet \
  -- get_audit_logs
# Filter entries where event_type == 6 (UNAUTHORIZED_ATTEMPT)
```

---

## Audit Configuration (Issue #412)

The on-chain audit trail is configurable via `set_audit_config` (admin-only)
and readable by anyone via `get_audit_config`.

### AuditConfig fields

| Field | Type | Default | Meaning |
|---|---|---|---|
| `enabled` | `bool` | `true` | Global switch for audit logging |
| `max_events` | `u32` | `1000` | Ring-buffer capacity |
| `log_unauthorized` | `bool` | `true` | Record `UnauthorizedAttempt` entries |

When no config has been stored, `AuditConfig::default()` is used — all
defaults apply automatically without an explicit `set_audit_config` call.

### Authorization

Only the contract admin may call `set_audit_config`. A non-admin caller
receives `NotAuthorized` and the stored config is not modified.
The failed attempt is itself logged as an `UnauthorizedAttempt` entry using
the **current** config, preventing a disable-then-probe attack.

### Config changes while paused

`set_audit_config` does not call `require_not_paused` — operators need to
be able to adjust audit settings during an incident freeze without first
unpausing (which may be undesirable while a security review is underway).

### Event

Every successful `set_audit_config` emits an `AuditConfigChangedEvent` with
topics `[admin]` and body fields `enabled`, `max_events`, `log_unauthorized`,
`timestamp`. The change is also appended to the audit log as an
`AuditConfigChanged` (code 14) entry.

---

## Audit Status

This contract has **not** been formally audited. Use at your own risk on mainnet until an audit is completed.

For production deployments, consider:

- Independent security audit
- Bug bounty program
- Staged rollout on testnet/futurenet first


---

### Index Repair (`repair_index`)

`count` and `verified` are maintained incrementally by every mutating call
(`register`, `remove`, `verify`, `revoke_verification`, batch operations,
…). Under normal operation they never need correcting — the property fuzz
suite (see [REGISTRY_INVARIANTS.md](REGISTRY_INVARIANTS.md)) exercises long
random operation sequences precisely to catch a code change that would make
them drift, before it ever reaches testnet or mainnet.

That fuzz coverage does not extend to state that reaches storage by some
path other than these public entry points — a bug in a future migration
step, a hand-crafted storage write during an incident, or an upgrade that
changes the counters' encoding. Nothing on-chain currently detects that
class of drift.

`repair_index(apply: bool)` (admin-only) recomputes `count` and `verified`
by walking the chunked username index and checking each entry's stored
record, independent of the counters themselves, and returns a
`RepairReport` with both the stored and recomputed values.

**When to use it:**

- After any incident that involved a manual/scripted storage write, a
  migration, or a WASM upgrade you are not fully confident preserved the
  counters.
- Whenever `get_stats()` or `get_health()` looks implausible relative to
  what an off-chain indexer's own tally of `Registered`/`Removed`/`Verified`
  events says it should be.
- As a routine post-upgrade sanity check, called once with `apply = false`.

**How to use it:**

1. Call with `apply = false` first. This is a pure read — it writes
   nothing — and returns whether `drifted` is `true` along with the stored
   vs. recomputed values for both counters.
2. Only if `drifted` is `true` and the recomputed values have been reviewed,
   call again with `apply = true` to write the corrected values. A call
   that finds no drift never writes, even with `apply = true`.

**What it deliberately does not do:** `repair_index` is never invoked
automatically by any other entry point — a silent repair on every call
would mask the very drift this operation exists to surface, and would let
an issue in one counter path go unnoticed behind an automatic fix on
another. Every repair is an explicit, auditable admin transaction.

Covered by `tests/repair_index.rs`, which drifts the counters against a
known-good fixture and checks both the dry-run report and the corrected
on-chain state after `apply = true`.

**Interaction with pending re-verify flags (Issue #857).** `repair_index`
recomputes **only** `count` and `verified`. It never reads, clears, moves, or
creates `PENDING_REVERIFY_KEY` flags, in either dry-run or apply mode. A
flag set after an address change stays set through a dry run, a successful
apply, and repeated no-op applies. Operators
must still reconcile flags with `get_pending_reverify(offset, limit)` and
clear them only through `verify` / `batch_verify` — an index repair must never
be used as a shortcut to hide a Wave address-change risk.

**Atomicity guarantee.** `apply = true` writes both `count` and `verified`
within the same contract invocation — there is no intermediate state an
observer can read where one counter has been corrected and the other has
not. `test_repair_index_apply_is_atomic_per_counter_no_partial_update`
drifts both counters to independently wrong values (in opposite directions)
and asserts a single `apply = true` call lands both on their recomputed
values together, never leaving either at its pre-repair corrupted value.
This is "atomic" in the sense Soroban actually offers: a contract invocation
either commits all its storage writes or none of them (a trap/abort rolls
back the whole call), so there is no path within one `repair_index` call
that persists a write to `count` but not `verified` — correctness here
means the repair never relies on a second call or any cross-invocation
state to finish correcting both counters.

**Dry-run write guarantee.** `test_repair_index_dry_run_never_writes_even_when_only_one_counter_drifts`
drifts only `verified` while `count` is already correct, to rule out an
implementation that skips the write only when every counter matches rather
than never writing in dry-run mode at all, and also runs several dry-run
calls back to back to confirm they never accumulate partial writes.

## Cross-network misuse (Issue #666, #809)

`initialize` records the executing network id, and every gated entrypoint
re-checks it via `require_initialized`. State initialized on pubnet and
executed on testnet �?" or the reverse �?" fails closed with `NetworkMismatch`
(code 30) before any write, so a rejected call leaves no partial state.

This network guard applies to pause-control entrypoints as well: `pause`,
`unpause`, `set_paused`, `emergency_pause`, and `clear_emergency_pause` all
route through `require_initialized` (and therefore
`require_matching_network`) before mutating pause state. A snapshot restored
on the wrong network cannot be paused, unpaused, or emergency-paused across
the network boundary.

Covered by the pubnet/testnet cases and pause/unpause mismatch cases in
`tests/network_mismatch.rs`.

## Reserved-name rejection is case-insensitive (Issue #781)

`storage::is_reserved` folds case via `utils::eq_ignore_ascii_case` before
comparing a candidate username against the reserved list, so `register`,
`rename`, and `add_reserved` all reject every case variant of a reserved
name (e.g. reserving `stellar` also blocks `Stellar`, `STELLAR`, and
`StElLaR`), not just the exact casing an operator typed. This matters for
Wave brand-impersonation protection: an attacker who finds that only the
literal reserved string is blocked could register a differently-cased
look-alike. The list itself stores entries as given (no case is
canonicalized on write), so `remove_reserved` also case-folds to let an
operator remove a reservation using any casing.

**Operator note on list maintenance:** names should be reserved using
their canonical/lowercase form where practical, since the list is small
(`MAX_RESERVED = 200`) and a human auditing it via `get_reserved_list`
benefits from a consistent casing convention — the case-fold comparison
makes this a readability convention only, not a correctness requirement.
Reserving `"Stellar"` and later trying to reserve `"stellar"` fails with
`AlreadyReserved` rather than creating a duplicate entry.

This repo does not perform homoglyph/Unicode-confusable normalization on
reserved-name comparisons; `is_reserved` is an ASCII case-fold only. If a
future Wave threat model requires blocking homoglyph variants (e.g.
Cyrillic lookalikes of Latin letters), that is a separate, not-yet-built
layer — see `tests/homoglyph_corpus.rs` for related (but distinct) existing
coverage of homoglyph handling elsewhere in the registry.

Covered by `tests/reserved_name_case_fold.rs`, which locks the
case-insensitive rejection behavior across `register`, `rename`,
`add_reserved`, `remove_reserved`, and the `is_reserved` query entrypoint.

## Username validation / reserved-list divergence (Issue #793)

Two independent checks gate a `github_username` at registration: the
syntactic validator `utils::is_valid_github_username` and the
admin-managed reserved-name list in `storage.rs` (exposed via
`add_reserved` / `remove_reserved` / `is_reserved`). Because these two
checks are maintained in separate modules, they could silently diverge —
for example a reserved entry whose case-folding does not match the
canonicalization the validator's own helpers use, letting a reserved,
Wave-sensitive name slip past registration under a different case.

`fuzz/fuzz_targets/username_reserved_consistency.rs` fuzzes this
boundary: it seeds the reserved list with a known entry, then feeds
arbitrary byte strings through both `is_valid_github_username` and
`is_reserved`, asserting neither panics and that `is_reserved` agrees
with `utils::eq_ignore_ascii_case` for any input that case-folds to a
reserved name. Corpus seeds live in
`fuzz/corpus/username_reserved_consistency/` and include exact-case and
mixed-case reserved names, a non-reserved valid username, an empty
string, and a syntactically invalid name (consecutive hyphens). Run with
`cargo +nightly fuzz run username_reserved_consistency` from `fuzz/`.
