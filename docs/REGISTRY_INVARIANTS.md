# Registry Invariants

These invariants help reviewers reason about safe contract changes. The
invariants below are enforced by the property fuzzing suite in `src/lib.rs` or
the opt-in scale harness, so a change that breaks one is caught before reaching
testnet.

Related docs: [ABI](ABI.md) · [ARCHITECTURE](ARCHITECTURE.md) · [SECURITY](SECURITY.md)

---

## Identity mapping

- A GitHub username maps to at most one Stellar address at a time.
- Registration changes should keep the total count in sync with stored records.
- Removal should clear lookup state and update export indexes consistently.
- Every username-keyed persistent read or existence check folds the username
  through `canon` (ASCII lowercase) before building its key, so `Alice`,
  `ALICE` and `alice` answer identically. This covers `get_record`,
  `set_record`, `remove_record`, `extend_record_ttl`, `has_record`,
  `build_record_proof` (which reads through `get_record`) and the
  `VERIFIED_AT_KEY` helpers (`get_verified_at` / `set_verified_at` /
  `clear_verified_at`) — Issue #1026. A new `REG_KEY` reader that skips `canon`
  reintroduces the case-variant gap.

## Reserved names and action cooldown

- The reserved-name list is case-insensitive and is capped at `MAX_RESERVED`
  (200) entries. Adding at the cap returns `ReservedListFull`; removing a name
  not present is idempotent and succeeds.
- `is_in_cooldown` / `is_registration_in_cooldown` use `now < last_action +
  cooldown`. At the exact expiry timestamp (`now == last_action + cooldown`)
  the cooldown is expired and the mutation is permitted.

## Username validation parity (Issue #1082)

`is_username_valid(name)` returns `true` exactly when `register` would accept
`name` as a username, and `max_username_len()` returns the length that guard
enforces (39). No input passes one and fails the other: every name
`is_username_valid` rejects makes `register` fail with `InvalidUsername`
(the first check after the `NotInitialized` / `Paused` gates), and every name
it accepts gets past the username guard. Clients that pre-validate with these reads therefore show the same
error the contract would return.

| Input | `is_username_valid` | `register` |
|---|---|---|
| Length 1, 38 or 39 (`max_username_len()`) | `true` | accepted |
| Empty, or length 40 and above | `false` | `InvalidUsername` |
| Leading, trailing or consecutive hyphens (`-a`, `a-`, `a--b`) | `false` | `InvalidUsername` |
| Leading or trailing underscore, spaces, other punctuation | `false` | `InvalidUsername` |
| Uppercase ASCII (`Alice`) | `true` | accepted (lookups are case-folded) |
| Any non-ASCII byte (accents, homoglyphs, zero-width, full-width, emoji) | `false` | `InvalidUsername` |

Length is measured in bytes, so a multi-byte character can never make a name
look shorter than it is. Covered through the generated contract client in
`tests/username_validation_boundaries.rs`; the wider Unicode corpus is in
`tests/homoglyph_corpus.rs`.

```bash
cargo test --test username_validation_boundaries
```

## Verification

- Only the configured admin can mark a contributor as verified.
- Verification should never replace address ownership checks.
- Verified count must only change when a record crosses the unverified/verified boundary.

---

## Hole policy (Issue #3)

**What is a hole**: Removal deletes the username from the ordered flat index, shifting
later offsets, and removes it from the chunk that contained it. The affected chunk
may therefore be underfilled; the chunked index is not rebalanced across chunk
boundaries until an explicit `compact_index` call. There are no placeholder records
in paginated exports.

**Why holes exist**: Rebalancing all chunk pages on every `remove` would rewrite
unaffected persistent chunks. Removal updates the ordered flat index and the affected
chunk; cross-chunk rebalancing is left as a separate, operator-driven maintenance
step.

**Wave exporter implications**: After one or more removals, the flat index and
chunk boundaries may no longer be evenly filled. Since removal shifts later offsets,
exporters must not continue from a cursor issued before a removal. Use the paginated
export APIs (`get_registered_paginated`, `get_public_paginated`) to walk the ordered
live records without skipping or duplicating entries across page boundaries.

**Merkle continuity after removals**: Each `ExportPage.merkle_root` commits only
to that page's returned records, in order; it is not a registry-wide root. Removal
changes the live ordered record set, so exporters must discard any in-flight
cursor and restart at `cursor = None` (the old cursor returns `InvalidCursor`).
The restarted pages contain only the remaining records, and each page root is
computed from those records without placeholder leaves for removed usernames.
Compacting the index does not change the live order or records, so it does not
change the exported pages or their Merkle roots.

**Operational guidance**:
- `remove` and `batch_remove` create holes but do not compact automatically.
- `compact_index` (admin-callable, permissionless in some configurations) rebuilds
  the index without holes. Run it after large batch removals to reclaim index space.
- Paginated exports work correctly with or without compaction — holes are transparent
  to them, so an exporter does not need to compact before fetching.
- A removal invalidates all previously issued pagination cursors
  (`InvalidCursor`); restart from `cursor = None` to resume the export.
- `compact_index` alone does not change the live order or index generation, so
  previously issued cursors remain valid across compaction.

**Test coverage**: `tests/registry_hole_policy.rs` asserts the membership property
(every flat-index entry has a live record and appears in the chunks; every chunked
entry appears in the flat index) across register / remove / compact sequences, at
chunk boundaries, and after the registry empties and refills. Its export continuity
test compares both paginated APIs and their page roots after boundary-spanning
removals against a registry containing exactly the surviving records, verifies
that a pre-removal cursor is rejected, and confirms compaction leaves exports
unchanged.

See also [DASHBOARD_SYNC.md § Handling Removals](./DASHBOARD_SYNC.md#handling-removals)
for the exporter recovery procedure after detecting a hole in a local mirror.

---

## Enumerated Invariants

| ID | Invariant | Enforced by |
|----|-----------|-------------|
| I1 | `get_stats().total` equals the number of live records | `assert_registry_invariants` |
| I2 | `get_stats().verified` equals the number of live records with `verified == true` | `assert_registry_invariants` |
| I3 | `get_verified_count()` never diverges from `get_stats().verified` | `assert_registry_invariants` |
| I4 | `verified <= total` at all times | `assert_registry_invariants` |
| I5 | The export index holds exactly one entry per live record (no leaks, no duplicates) | `assert_registry_invariants` |
| I6 | Every username resolves to the address last registered for it, with the expected verification flag | `assert_registry_invariants` |
| I7 | A pending-reverify page scan never exceeds its limit: `0` means 20, `100` is the maximum, `>100` fails with `InvalidBatchSize` before scanning (Issue #847) | `src/storage.rs` boundary tests |
| I8 | A `PENDING_REVERIFY_KEY` flag is an attribute, not an index filter: flagged users remain in identical positions across all three export walks (Issue #853) | `tests/pagination_parity.rs` |
| I7 | A rejected operation moves no counter and mutates no record | `test_fuzz_failure_paths_leave_invariants_intact` |
| I8 | Counters never underflow, including removal attempts against an empty registry | `test_fuzz_counters_never_underflow_on_empty_registry` |
| I9 | A complete paginated export visits every live username exactly once, with no duplicate, skip, or reorder across chunk boundaries | `test_paginated_export_at_10k_users` |
| I10 | After remove → compact → re-register of the same names, `count` and `vcount` stay in sync with the live record set and the chunked index stays hole-free | `test_issue306_remove_compact_reregister_counter_parity` |
| I11 | After mixed `batch_verify` / `batch_remove` calls (duplicates, unregistered names), `get_stats().total` equals the enumerable index length and `verified` equals live verified records | `tests/counter_proofs.rs::proof_counters_match_index_under_mixed_batches` |
| I12 | A rejected batch (`InvalidBatchSize`) moves no counter and leaves the index untouched | `tests/counter_proofs.rs::proof_rejected_batch_moves_no_counter` |
| I13 | A pagination cursor decodes only against the `INDEX_GEN` it was issued under; a cursor from any other generation (older, newer, or across the `u32::MAX` wrap) returns `InvalidCursor` on both `get_public_paginated` and `get_registered_paginated` | `test_public_paginated_rejects_cursor_from_any_other_generation`, `test_generation_wraps_at_u32_max_and_still_invalidates_cursors` |
| I14 | `limit == 0` means `DEFAULT_PAGE_LIMIT` (20) on every registry export entrypoint; role enumeration is the sole exception at `MAX_ROLE_PAGE_LIMIT` (50) | `test_limit_zero_defaults_across_export_entrypoints`, `test_limit_zero_defaults_pending_reverify_and_role_holder_cap` |
| I15 | A `limit == 0` cursor is still generation-checked; stale cursors fail with `InvalidCursor`, over-cap limits fail with `InvalidBatchSize`, and an empty registry fails with `NotInitialized` | `test_limit_zero_failure_paths_reject_stale_cursor_and_bad_config` |
| I16 | A dual-control batch-remove proposal is live only while `now < proposed_at + BATCH_REMOVE_PROPOSAL_TTL_SECS`; at the exact boundary it is expired, cleared on execute, and replaceable by a fresh proposal | `test_proposal_is_executable_one_second_before_ttl`, `test_proposal_exactly_at_ttl_is_expired_and_cleared`, `test_stale_proposal_replacement_respects_ttl_boundary` |
| I17 | Pending re-verification flags never gate export or attestation reads; `ExportPage` XDR and `ExportAttestation::digest` are independent of `PENDING_REVERIFY_KEY` except through normal record changes | `tests/export_page_layout.rs::pending_reverify_attestation` |
| I18 | After removals, restarting export returns the ordered live records only, with each page root matching those records; compaction preserves the same pages and roots | `tests/registry_hole_policy.rs::test_export_merkle_roots_remain_continuous_after_removals_and_compaction` |

### Pending reverify flags are advisory (Issue #864)

A Wave address rotation can leave some usernames flagged in
`PENDING_REVERIFY_KEY` while auditors still need a signed export. The flag is
a per-username persistent marker, not an `ExportPage` field: `export_attestation`
succeeds with any subset of records flagged, returns the same page as
`get_registered_paginated`, and hashes only that page. Admin auth,
initialization, and cursor validation remain enforced — flags do not weaken
these checks. See [ABI.md § Signed export attestation](ABI.md#signed-export-attestation-issue-223).

### Cursors from other index generations (Issue #693)

Every cursor embeds the `INDEX_GEN` (`idx_gen` instance key) current when it
was issued; `remove` bumps the generation because it shifts every later
position. `decode_cursor` (`src/storage.rs`) rejects any mismatch — not only
older generations — so a stale or forged cursor can never resume at a drifted
offset and leak or skip records. The bump **wraps** at `u32::MAX` instead of
saturating: a saturating counter would freeze at `u32::MAX`, and every later
removal would leave outstanding cursors valid against a shifted index.

Recovery for clients is unchanged: on `InvalidCursor`, restart from
`cursor = None` (see [DASHBOARD_SYNC.md](DASHBOARD_SYNC.md)). Covered by the
I13 tests in `tests/cursor_pagination.rs`.

### Zero-limit defaults (Issue #803)

`limit = 0` is a request for the default page size, not an empty page. The
registry exports (`get_registered_paginated`, `get_public_paginated`,
`export_attestation`, `get_registered_page`, `get_pending_reverify`) all use
`DEFAULT_PAGE_LIMIT = 20`. This does not relax any guard: cursors issued with
`limit = 0` still carry the index generation and fail with `InvalidCursor`
after a removal, and the initialization / batch-size checks still apply.
`get_role_holders` intentionally uses `MAX_ROLE_PAGE_LIMIT = 50`, so its `0`
is not interchangeable with the registry default — indexers must not assume a
single zero-limit constant across all paged reads.

### Dual-control proposal expiry (Issue #805)

`is_batch_remove_proposal_expired` uses `>=`, aligning the batch-remove window
with the upgrade-expiry convention: the exact `proposed_at + 86_400` second is
already expired. `execute_batch_remove` clears the stale slot and returns
`NoPendingBatchRemove` without removing records; `propose_batch_remove`
treats that same slot as replaceable. A proposal kept for audit purposes must
therefore be read before the boundary, not at it.

### `get_verified_count()` / `get_stats().verified` parity (Issue #90)

I3 above is also exercised directly, outside the fuzz suite, by
`test_verified_count_parity_across_all_mutation_paths` in `src/lib.rs`. That
test asserts `get_verified_count()` and `get_stats().verified` agree after
every mutation path that touches verification state — `register` (including
an address-change re-register), `verify`, `revoke_verification`, `remove`,
a re-verify cycle, and the empty registry — so the two counters cannot drift
apart silently. See [ABI.md#get_verified_count---u32](ABI.md#get_verified_count---u32).

### Verification timestamp lifecycle (Issue #1007)

`VERIFIED_AT_KEY` records the ledger timestamp of the last successful
`verify()` (`mark_verified` writes it). The timestamp is part of expiry
correctness (`is_verification_expired` compares `now >= verified_at + expires_in`):

- **Set on verify / re-verify:** every successful `verify()` stores the current
  ledger timestamp, so a re-verify after expiry resets the clock from the new
  verification time (not the stale one).
- **Cleared on revoke:** `revoke_verification` removes `verified_at` alongside
  clearing `verified`, so a revoked (or revoked-after-expiry) record cannot keep
  a stale timestamp that would make a future verification look older than it is.
- **Never older than registration:** `verify()` records `env.ledger().timestamp()`
  at the time of verification; callers must not persist a verification timestamp
  earlier than the record's `registered_at`.

Regression coverage: `src/verified_at_tests.rs` asserts revoke clears the
timestamp, re-verify writes a fresh timestamp, expiry is computed from the new
value, and failure paths (`NotVerified` revoke / `NotRegistered` verify) leave
no timestamp behind.

### Verification expiry window (Issue #1080)

`config_verification(caller, attestation, expires_in, threshold)` stores the
window that `get_verification_expiry`, `is_verification_active`, and the
payout lookup `get_address_if_verified` all read:

- **Expiry instant:** `get_verification_expiry(u) == verified_at + expires_in`
  (saturating), where `verified_at` is the ledger time of the last successful
  `verify()`. It is `None` when expiry cannot apply: not registered, not
  verified, revoked, no config, or `expires_in == 0`. It reports the deadline
  even after it has passed.
- **Boundary:** a verification is active while `now < verified_at + expires_in`.
  At the exact expiry second it is expired: `is_verification_active` is
  `false` and `get_address_if_verified` returns `NotVerified` (code 6), so an
  expired verification stops resolving a payout address. The raw
  `ContributorRecord.verified` flag from `get_address` is **not** cleared
  (expiry is lazy), so payout tooling must never read it directly.
- **Config applies to all verifications:** the window is read at query time,
  not copied at verify time. Configuring it applies to every verification,
  including ones made before `config_verification` was called — a
  verification older than the window stops paying out immediately.
- **One-shot, admin-only config:** `config_verification` is admin-only
  (`NotAuthorized` for anyone else), refused while paused (`Paused`) or before
  `initialize` (`NotInitialized`), and can be called only once
  (`AlreadyInitialized` afterwards; the stored window is unchanged). A
  rejected call stores no configuration. `get_verification_config` returns
  `None` until the first successful call.
- **Renewal:** re-verifying after expiry writes a new `verified_at`, so the
  next deadline is computed from the new verification time.

Regression coverage, entirely through the generated contract client:
`tests/verification_expiry.rs`.

```bash
cargo test --test verification_expiry
```

### Verification carry-over rule

Re-registering an existing username keeps `verified == true` **only** when the
new Stellar address equals the stored one. Any address change resets the record
to unverified and decrements the verified count. The fuzz model mirrors this
rule directly, so a change to the carry-over logic surfaces as an I2 or I6
failure.

### Remove → compact → re-register parity (Issue #306)

`remove` then `compact_index` then a re-register of the same names is the
combination most likely to let the flat index, the chunked index, and the
`count`/`vcount` counters drift apart. `test_issue306_remove_compact_reregister_counter_parity`
in `tests/integration.rs` exercises it at a scale that fills several `CHUNK_SIZE`
chunks: it fills 400 records (8 chunks), removes a middle band to leave holes,
compacts, re-registers the exact same names at new addresses, then asserts
`get_stats().total`, `get_verified_count()`, the chunked index, and a full
paginated walk all agree with the live record set (I10).

### Merkle roots bind the endpoint's exported records (Issue #797)

Both `get_registered_paginated` (admin) and `get_public_paginated` return an
`ExportPage` whose `merkle_root` commits to that page's returned `records` in
order (see `src/merkle.rs`). The record sets are not always identical:
`get_public_paginated` replaces both `stellar_address` and `payout_address`
with the zero/burn address for unverified contributors, while the admin export
retains the stored addresses. Consequently, roots for the same `cursor`/`limit`
must match only when the returned records match; a public root must never be
compared to an admin root as if it attested to unreduced private fields.

`tests/merkle_export.rs::test_public_export_redacts_unverified_addresses_and_commits_to_redaction`
asserts that verified addresses stay visible, both unverified addresses are
zeroed in the public page, the public root is computed over those redacted
records, and substituting the private address invalidates that root. Existing
same-window parity tests cover windows whose exported records match. A consumer
must use the root from the same API and returned page it is verifying.

### Mid-export reverify flag changes and Wave audit restart requirement

`src/merkle.rs` encodes each leaf from `(github_username, stellar_address,
verified)` and deliberately excludes `PENDING_REVERIFY_KEY` (`pend_rev`) and
`ContributorRecord::is_bot`. During a multi-page export (`get_registered_paginated`,
`get_public_paginated`, or `export_attestation`):

- **Per-page root validity holds:** In-place verification and reverify transitions
  (`register` / `register_sponsored` address change setting `pend_rev = true` and
  `verified = false`, `execute_address_rotation`, `verify`, `batch_verify`,
  `verify_with_oracle_proof`, `revoke_verification`) do **not** bump
  `INDEX_GEN_KEY` (`idx_gen`). In-flight cursors continue to decode, and each
  returned `ExportPage::merkle_root` accurately commits to that page's returned
  `records` as of the ledger at which that page was read.
- **Torn multi-page audits and stale proofs fail:** Because paginated reads are
  not snapshot-isolated across multiple ledgers, flipping a record's `verified`
  or `stellar_address` state mid-export invalidates prior proofs for that record
  and causes a stitched multi-page export (`page1 ++ page2`) to diverge from a
  single-shot snapshot root if an already-exported page changed before the walk
  completed.
- **Restart requirement for Wave audits:** Any whole-registry Wave audit must
  either pause writes (`pause` / `set_paused`) for the export window or detect
  mid-export drift (`get_last_event_ledger()`, `get_stats()`, or
  `export_attestation().ledger` advancing) and **restart from `cursor = None`**.
  Index-shifting operations (`remove`, `batch_remove`, `complete_challenge`, and
  `rename` migrating `pend_rev`) bump `INDEX_GEN_KEY` and enforce restart directly
  with `ContractError::InvalidCursor` (code `52`).

Covered by `tests/merkle_export.rs` (`test_mid_export_reverify_flag_flip_*`,
`test_stale_pre_reverify_proof_fails_against_post_reverify_page_root`, and
`test_mid_export_rename_with_reverify_flag_invalidates_cursor_forcing_restart`).

### Challenge-period operations preserve count invariants (Issue #214)

The squatter-challenge flow (`start_challenge`, `cancel_challenge`,
`complete_challenge`, `get_challenge`) sits **outside** the registry counters:

- `start_challenge` and `cancel_challenge` write only the per-username
  `(chllng, username)` challenge record. They never touch `COUNT_KEY`,
  `VCOUNT_KEY`, the flat/chunked index, or any `ContributorRecord`, so I1–I6
  are unaffected by them and no fuzz arm is needed for them.
- `complete_challenge` removes a live record and decrements the counters
  through exactly the same code paths `remove` uses (`remove_record` +
  `remove_from_index` + saturating decrements), so I1, I2, and I5 hold after a
  completed challenge exactly as they do after a `remove` — and the `remove`
  path itself *is* fuzz-covered, so the count-affecting branch needs no
  separate arm.
- A registrant's self-`remove` during the challenge window clears the
  challenge atomically (`remove` calls `remove_challenge` on success) and
  follows the ordinary `remove` counter path.
- Every rejected challenge call — `ChallengeAlreadyActive`,
  `ChallengeNotResolvable`, `NoChallengeActive`, `NotAuthorized`, `Paused` —
  returns before any state write, so I7 (rejected operations mutate nothing)
  applies unchanged.

End-to-end coverage for all of the above lives in `tests/challenge.rs`.

---

## How the Fuzzing Works

The suite lives alongside the unit tests in `src/lib.rs` under the
`// === Issue #200: Property fuzzing suite` section.

- **No external fuzzing crate.** The contract is `#![no_std]`, which rules out
  `proptest` and `arbitrary`. The suite uses a small xorshift64 generator
  (`Prng`) instead.
- **Deterministic seeds.** Seeds come from the checked-in corpus
  `tests/fuzz/seeds.txt` (Issue #331), loaded via `fuzz_seeds()`. Setting the
  `FUZZ_SEEDS` env var (comma-separated hex or decimal, at least 4) overrides
  the corpus for exploration. A CI failure reproduces locally by rerunning the
  same test; append any seed that finds a bug to the corpus.
- **Shadow model.** `Shadow` mirrors the registry outside contract storage.
  Every assertion compares contract state against that independent model, so a
  bug in the contract's own counters cannot mask itself.
- **Operation mix.** Each step picks a random username slot and one of
  `register`, `verify`, `revoke_verification`, or `remove`. Operations the model
  predicts will fail are asserted to return the exact expected `ContractError`,
  so both success and failure paths are covered.
- **Invariants after every step**, not only at the end of a run, so the failing
  operation is the one reported.

### Running

```bash
cargo test fuzz              # invariant suite only
cargo test                   # full suite
make fuzz                    # cargo test --lib fuzz; fails if 0 tests ran (CI runs this)
make fuzz FUZZ_SEEDS=0x1,0x2,0x3,0x4   # explore with custom seeds
make fuzz-parser                 # dedicated export-cursor libFuzzer smoke (1000 runs)
make fuzz-parser FUZZ_RUNS=0     # keep fuzzing locally until interrupted
make check                   # fmt + clippy + test + build
```

The dedicated `fuzz/export_cursor` target calls the public paginated export
with arbitrary 8-byte cursors and bounded page limits. It checks that valid
offsets return bounded pages and malformed generations or out-of-range
offsets return `InvalidCursor`, without traps or unbounded allocation. Its
binary seeds live in `fuzz/corpus/export_cursor/`. Install `cargo-fuzz` and
the Rust nightly toolchain before running `make fuzz-parser`; CI can use the
default finite run count. Reproduce any crash from the saved artifact with
`cargo +nightly fuzz run export_cursor fuzz/artifacts/export_cursor/<file>`
and keep a minimized reproducer in the corpus. This parser target complements
the deterministic registry-state invariant suite above.

The same decode contract is replayed deterministically by the soak property
tests in `tests/cursor_pagination.rs` (`test_soak_valid_cursor_prologue`,
`test_soak_export_cursor_decode_never_panics`,
`test_soak_generation_bump_invalidates_old_cursors`, Issue #650): fixed seeds
from `tests/fuzz/seeds.txt` drive thousands of forged-cursor permutations
through the public export path and assert adversarial bytes return
`InvalidCursor` without ever panicking, and that a generation bump (any
removal) invalidates previously valid cursors (I9). Default budget is 512
iterations per seed for CI; override with `CURSOR_SOAK_ITERATIONS`, or run
`make soak-cursor` (`CURSOR_SOAK_ITERATIONS=20000`) for a long local soak.

### 10k-user pagination scale test

The host-side integration harness `test_paginated_export_at_10k_users` inserts
10,000 deterministic usernames, which fills 200 `CHUNK_SIZE`-50 chunks. It
walks both the admin and public cursor-based exports with 100-record pages and
asserts the total, page sizes, cursor progression, and exact username sequence.
The test disables Soroban test-environment resource limits because registration
and the full host-side walk are intentionally larger than a single mainnet
invocation. It is feature-gated and excluded from the default fast suite.

Run it with:

```bash
make test-scale
```

This is a local or scheduled load check; it does not represent a mainnet
transaction or deployment test.

### Coverage profile

| Test | Steps | Purpose |
|------|-------|---------|
| `test_fuzz_invariants_hold_across_random_operation_sequences` | every corpus seed × 64 | Broad operation mixing |
| `test_fuzz_invariants_hold_at_contributor_scale` | 256 | Repeated churn on 16-username pool (stresses chunk boundaries) |
| `test_fuzz_failure_paths_leave_invariants_intact` | 48 | Rejected operations are side-effect free (I7) |
| `test_fuzz_counters_never_underflow_on_empty_registry` | 32 | Saturating-arithmetic guard (I8) |

### Extending the suite

When adding a contract function that mutates state:

1. Add a match arm in `run_fuzz_session` covering the new operation.
2. Update `Shadow` so the model predicts the new state transition.
3. Add the resulting invariant to the table above.

A new mutating function with no fuzz arm is a review blocker. The lone
documented exception is the challenge-period flow (Issue #214): its mutators
either never touch registry counters (`start_challenge` / `cancel_challenge`)
or remove a record through the already-fuzzed `remove` counter path
(`complete_challenge`) — see *Challenge-period operations preserve count
invariants* above. Any other registry-mutating function must be modelled and
fuzzed.

---

## Bounded Model-Check Proofs for Counter Invariants (Issue #241)

### Why bounded model checking instead of Kani

[Kani](https://model-checking.github.io/kani/) provides LLVM-level symbolic
execution, but requires a separate LLVM toolchain and adds significant time to
every CI run. The issue allows a smaller checker as long as it is
machine-checked and not merely prose.

The harnesses in `tests/counter_proofs.rs` use **exhaustive enumeration over
small, bounded domains**: they cover every reachable state up to a bounded
number of operations. For counter arithmetic with no unbounded loops this is
equivalent to bounded model checking — a pass is a machine-verified proof for
the bounded domain, not a probabilistic sample.

### Proved invariants

| ID | Invariant | Harness | Bounded domain |
|----|-----------|---------|----------------|
| P1 | `verify` increments `verified_count` by exactly 1 | `proof_verify_increments_verified_count` | 1 register + 1 verify |
| P1b | Verifying N records increments by exactly N | `proof_verify_increments_count_by_n` | N ∈ {2, 4, 8} |
| P2 | `remove` of verified record decrements `verified_count` by 1 | `proof_remove_decrements_verified_count` | 1 register + 1 verify + 1 remove |
| P3 | `remove` of unverified record does NOT touch `verified_count` | `proof_remove_does_not_decrement_count_for_unverified` | 1 register + 1 remove |
| P4 | `verify` is idempotent — second call does NOT double-increment | `proof_verify_is_idempotent_on_verified_count` | 1 register + 2 verify |
| P5 | `verified <= total` after every operation | `proof_verified_never_exceeds_total_exhaustive` | N ∈ {1, 2, 3, 4} × all phases |
| P6 | Counters never underflow (saturating-arithmetic guard) | `proof_counters_never_underflow` | 32 remove-spam attempts; 4 register + partial verify + full remove |
| P7 | `revoke_verification` decrements and is idempotent | `proof_revoke_decrements_and_is_idempotent` | 1 register + 1 verify + 2 revoke |

### Running the proof harness

```bash
# Run all proof harnesses
cargo test --test counter_proofs

# Run with output (shows the bounded domain being exercised)
cargo test --test counter_proofs -- --nocapture
```

CI runs these in the dedicated `counter-invariant-proofs` job
(see `.github/workflows/ci.yml`). The job is also indirectly run by the main
`quality` job via `cargo test` so every PR is covered.

### Saturating vs wrapping counters

The proofs in P6 specifically guard against the `saturating_sub` vs
`wrapping_sub` distinction. The contract uses saturating arithmetic
(`saturating_sub`) for all counter decrements, so an attempted underflow
saturates to 0 rather than wrapping to `u32::MAX`. P6 asserts both that:

1. Failed `remove` calls return `ContractError::NotRegistered` and leave
   counters at 0 (no side effects on invalid input).
2. After removing all records from a partially-verified registry, both
   `total` and `verified` reach 0 and neither counter ever equals `u32::MAX`.

### Unregistered-verify guard

P3 documents the "unregistered verify" edge case: the contract returns
`ContractError::NotRegistered` before touching any counter, so a verify
call on a non-existent username cannot inflate `verified_count`. This is
covered by the property-fuzzing suite (I7) and confirmed by P3 and P6.

### Pagination parity soak (randomized cursor walk)

`tests/pagination_parity.rs::test_parity_soak_random_cursor_walk` seeds a
23-record registry (deliberately not a multiple of common page sizes),
removes one middle record, then walks both `get_registered_paginated`
(admin) and `get_public_paginated` (public) end-to-end with a randomized page
`limit` per call (1–7), re-seeded per iteration with a small xorshift32 PRNG
— no external fuzz dependency required. It asserts the full ordered username
sequence collected by both APIs is identical across all iterations, proving
cursors stay interchangeable between the admin and public variants (per the
`get_public_paginated` doc comment) under varied limit sequences, not just
the fixed limits the other parity tests use.

Run it locally with more iterations than the CI default of 6:

```bash
SOAK_ITERATIONS=50 cargo test --test pagination_parity test_parity_soak_random_cursor_walk -- --nocapture
```

Unset `SOAK_ITERATIONS` to fall back to 6 seeded runs, which keeps default
`cargo test` fast and deterministic.

### Extending the proof suite

When adding a contract function that mutates `total` or `verified`:

1. Add a `proof_*` test in `tests/counter_proofs.rs`.
2. Add a row to the table above with the bounded domain.
3. Ensure the harness asserts the parity invariant (`stats().verified ==
   get_verified_count()`) after every mutating step.
