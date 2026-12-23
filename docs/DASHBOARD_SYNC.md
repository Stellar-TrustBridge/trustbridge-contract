# Dashboard & Indexer Sync Guide

The TrustBridge dashboard and indexer consumers combine Soroban contract state with Horizon API checks to ensure secure, efficient payout readiness and contributor index synchronization.

## ABI Event Reference

All contract events are documented with their topic and data field layouts in
[docs/ABI.md#events](ABI.md#events). Indexers should use that section as the
source of truth for topic symbols, field names, and types — mismatches between
docs and on-chain `#[contractevent]` definitions are tracked as documentation
bugs.

Cursor pagination over mirrored events must decode **topics** and **data**
separately ([EVENT_INDEXING.md](EVENT_INDEXING.md)). `topic[0]` is always the
snake_case event symbol. Additional `#[topic]` fields follow in struct order
(Soroban allows at most a handful of indexed topics; this contract uses at most
two extra). Remaining fields are in the XDR **data** map, in the order listed
below — do not assume struct declaration order if you are looking at a wrapper
type; these rows match `src/events.rs` emission.

| Event | Topic symbol | Key data fields |
|---|---|---|
| `RegisteredEvent` | `registered_event` | `stellar_address`, `timestamp`, `sponsor`, `domain` |
| `BotStatusChangedEvent` | `bot_status_changed_event` | `is_bot`, `actor`, `timestamp`, `domain` |
| `VerifiedEvent` | `verified_event` | `stellar_address`, `timestamp` |
| `VerificationRevokedEvent` | `verification_revoked_event` | `stellar_address`, `timestamp` |
| `RemovedEvent` | `removed_event` | `stellar_address`, `timestamp` |
| `UpgradedEvent` | `upgraded_event` | `version`, `timestamp` |
| `PausedEvent` / `UnpausedEvent` | `paused_event` / `unpaused_event` | `timestamp` |
| `RoleGrantedEvent` / `RoleRevokedEvent` | `role_granted_event` / `role_revoked_event` | `role`, `admin`, `timestamp` / `admin`, `timestamp` |
| `RoleGrantPendingEvent` | `role_grant_pending_event` | `address` (topic), `role`, `admin`, `activate_at`, `timestamp` — queued behind `set_role_delay`; see [subgraph handler mapping](subgraph/README.md) and [ADMIN_RUNBOOK timelocked grants](ADMIN_RUNBOOK.md#timelocked-role-grants-issue-220) |
| `AdminTransferProposedEvent` | `admin_transfer_proposed_event` | `new_admin` (topic), `proposed_by`, `executable_at`, `timestamp` — see [subgraph handler mapping](subgraph/README.md) |
| `AdminTransferCancelledEvent` | `admin_transfer_cancelled_event` | `cancelled_by` (topic), `timestamp` — see [subgraph handler mapping](subgraph/README.md) |
| `AdminTransferExecutedEvent` | `admin_transfer_executed_event` | `new_admin` (topic), `previous_admin`, `timestamp` — see [subgraph handler mapping](subgraph/README.md) |

> **Bot flag:** update the dashboard's `is_bot` column from `BotStatusChangedEvent`
> instead of re-exporting the registry; the latest event per `github_username`
> (by ledger order) is authoritative.

> **Pause events:** `admin` is an indexed topic. `reason_code` and `domain` are
> data fields. `EmergencyClearedEvent` has no reason code.

> **RoleGrantPendingEvent:** decode `role`, `admin`, `activate_at`, and
> `timestamp` from data. Only `address` is topic-indexed besides the symbol.

## Features & Integration Overview

1. **Chunked Username Index (Issue #2)**: Contributor usernames are stored in chunked persistent vectors (50 items per chunk) to avoid storage entry size limits at scale.
2. **Paginated Cursor Export (Issue #1)**: Export endpoints (`get_registered_paginated` and `get_public_paginated`) accept a zero-based offset `cursor` and item count `limit` to retrieve records deterministically without exceeding gas or frame limits.
3. **Hardened Public Reads (Issue #3, clarified by Issue #294)**: `get_public_paginated` allows unauthenticated dashboard reads with capped limits (`MAX_PAGE_LIMIT = 100`). It **remains available while the contract is paused** — the pause circuit breaker stops state mutations only, so a dashboard/indexer can keep syncing through a maintenance or security freeze. See the pause-conformance matrix in [ARCHITECTURE.md](ARCHITECTURE.md#public-reads-vs-pause-conformance-matrix-issue-294).
4. **Makefile Admin Invoke Targets (Issue #30)**: Convenient CLI commands for operators to query and manage registry state.

Contract verification proves the registry entry was approved; Horizon readiness proves the address can receive the selected asset.

## has_record lookup optimization (Wave #40)

`has_record(github_username) -> bool` is now exposed as a contract entry
point. Dashboard and indexer consumers that only need an existence check
(e.g. "is this username already registered?" during a form validation, or a
membership check while paging through webhook events) should call it instead
of `get_address`:

- `has_record` avoids deserializing the full `ContributorRecord`.
- `get_address` should still be used whenever the caller actually needs
  `stellar_address`, `registered_at`, or `verified`.

Tests for this behavior live alongside the contract in `src/lib.rs`
(`test_has_record_reflects_registration_state`) and `src/storage.rs`
(`test_has_record_true_after_set_record`).

## Paginated registry reads (Wave #41 / Issue #143)

`get_all_registered` returns the entire index in one call, which doesn't
scale as the registry grows. Use `get_registered_page(offset, limit)`
instead when syncing incrementally — it walks the same admin-gated index but
in bounded chunks, so a dashboard/indexer sync job can page through without
risking a resource-limit failure on a large registry. See
`test_get_registered_page_paginates_and_gates_on_admin` in `src/lib.rs`.

### Recommended page size versus budget

`MAX_PAGE_LIMIT = 100` is a ceiling, not a recommendation. `limit > 100` is
clamped to `100` rather than rejected, and a page that materializes too many
ledger entries fails the whole invocation (no partial page).

| Reader | Endpoint | Recommended `limit` |
|--------|----------|--------------------:|
| Public dashboard poll | `get_public_paginated` | `20` (`DEFAULT_PAGE_LIMIT`) |
| Indexer backfill | `get_public_paginated` | `50` (`CHUNK_SIZE`) |
| Admin export | `get_registered_paginated` | `50` |
| Recovery after an OOG | Either | `10`, then increase |

Typical oversized-page symptoms are `Budget exceeded` / instruction-limit
errors, ledger-footprint errors, and RPC timeouts. On any of them, halve the
limit and retry from the last successful `cursor`; do not treat the failure as
an empty registry. A request of 150 returning 100 rows is the silent clamp,
not a dropped page.

Full budget model, CLI examples, and reproduction commands:
[BENCHMARK_BUDGETS.md](BENCHMARK_BUDGETS.md). Field semantics:
[ABI.md § ExportPage](ABI.md#exportpage).

### Invalid cursor reason codes (Issue #859)

The contract deliberately reports **one** reason code for every cursor decode
failure: `InvalidCursor` (code 52). It does not distinguish a malformed/out-of-
range offset from a cursor issued against a different `index_gen`; both are
unsafe to resume and both fail with the same stable code. Do not infer a more
specific on-chain error than the ABI promises.

For operator triage, compare recent removals with `get_health_probes().index_gen`
from [CONTRACT_HEALTH.md](CONTRACT_HEALTH.md#pre-wave-probes-issue-668):

- `index_gen` changed since the cursor was issued → stale generation; restart
  from `cursor = None`. Removal/batch events identify the cause.
- `index_gen` unchanged but the offset is beyond the registry size → malformed
  or hand-crafted cursor; restart from `cursor = None` and never construct
  cursors client-side.

Either way the recovery is identical and idempotent: restart from `None` and
replay the export with idempotent upserts. `tests/cursor_pagination.rs` pins
both failure paths to `InvalidCursor`.

## Handling Removals (Issue #3)

### What happens when a username is removed

When `remove` or `batch_remove` removes a username from the registry:
1. The record is deleted from persistent storage.
2. The flat username index is **not compacted** — the removed username's position
   becomes a hole (an empty slot).
3. The chunked index mirrors this: the chunk that held the removed username now
   has one fewer live entry, but the chunk structure is not rebuilt.
4. `count` and `verified` counters decrement immediately.

**Wave exporter implications**: After removals, the index may contain gaps.
Iterating by sequential integer offset (e.g., `for i in 0..count`) and expecting
a live record at every position will skip records after the first hole. This is
a bug in the exporter, not the contract.

### How paginated exports handle holes correctly

Both `get_registered_paginated` (admin) and `get_public_paginated` walk the
index by **cursor**, not by assuming dense offsets. The returned `next_cursor`
is an opaque token that embeds the index generation and the next valid position.
When the contract encounters a hole, it skips it internally and advances to the
next live record without exposing the gap to the caller. The page never contains
empty slots; `has_more` and `next_cursor` guide the caller to the next batch.

**Usage**:
```rust
let mut cursor = None;
loop {
    let page = get_public_paginated(cursor, 50);
    for (username, record) in page.records {
        // process record
    }
    if !page.has_more {
        break;
    }
    cursor = page.next_cursor;
}
```

This walks the entire registry exactly once, regardless of holes, and never
skips or duplicates records.

### Recovery after detecting a hole in a local mirror

If your exporter built a local mirror by iterating integer offsets (the wrong
approach) and now discovers missing records:

1. **Clear the local mirror** or mark all entries as stale.
2. **Restart from `cursor = None`** using the paginated export APIs.
3. Walk to completion using `next_cursor` and `has_more`.
4. Mark each record as fresh in the local store.
5. Purge any stale entries that were not refreshed.

**Do not** try to patch the local mirror by guessing which offsets were holes.
The contract's internal index layout is not part of the ABI; only the paginated
export APIs are.

### Compaction (optional, operator-driven)

`compact_index` (admin-callable, permissionless in some configurations) rebuilds
the flat and chunked indexes without holes, reclaiming space and restoring dense
sequential iteration. After compaction:
- Previously issued cursors become invalid (`InvalidCursor` error).
- Exporters must restart from `cursor = None`.
- The index generation counter increments, which is how cursors detect staleness.

**When to compact**: After large batch removals (10+ entries, or whenever the
operator wants to reclaim index space). Compaction is **not required** for
correctness — paginated exports work with or without it.

**Guidance for Wave operators**: Schedule compaction during low-activity windows
(maintenance, post-incident cleanup) to avoid invalidating in-flight exporter
cursors. Document the compaction in the operator runbook so incident responders
know why cursors were invalidated.

See also: [REGISTRY_INVARIANTS.md § Hole Policy](./REGISTRY_INVARIANTS.md#hole-policy)
for the full invariant definition and test coverage.

## Event Idempotency & Replay Handling
## Event lag signal (Issue #282)

### What it is

`get_last_event_ledger() -> u32` returns the ledger **sequence** containing the
most recently emitted contract event. `0` means the instance has not emitted
any event yet. The value is stored in cheap instance storage and updated as part
of the same invocation that publishes each event, so it is always consistent
with on-chain state.

### Who updates it

Every event-publishing code path in the contract calls `event_domain()`, which
in turn calls `set_last_event_ledger`. This covers:

- `register` / `register_sponsored`
- `verify` / `batch_verify`
- `revoke_verification`
- `remove` / `batch_remove` / `execute_batch_remove`
- `rename`
- `pause` / `unpause` / `set_paused` / `emergency_pause` / `clear_emergency_pause`
- `set_role` / `remove_role` / `set_role_with_expiry`
- `add_verifier` / `remove_verifier`
- `upgrade` / `attest_upgrade`
- Challenge lifecycle: `start_challenge`, `cancel_challenge`, `complete_challenge`
- Rotation lifecycle: `request_address_rotation`, `execute_address_rotation`, `cancel_address_rotation`

If the contract is paused and no events are emitted, the cursor does not
advance — which is itself a useful signal for dashboards monitoring freeze
windows.

### How to use it — indexer lag detection

```
watermark = highest ledger fully applied in the indexer's database

loop:
  last = get_last_event_ledger()   # one cheap instance-storage read
  if watermark < last:
    events = horizon.getEvents(startLedger=watermark+1, endLedger=last)
    apply_events_in_order(events)
    watermark = last
    commit_database_transaction()
  else:
    # no known lag; indexer is current
    sleep(poll_interval)
```

Rules:
1. Advance `watermark` only **after** the database transaction that records the
   events commits. A crash between fetching and committing is safe to replay
   because applying an already-applied event is idempotent (upsert semantics —
   see the idempotency table above).
2. If `watermark >= last_event_ledger`, the indexer has no known contract lag.
   Network-level latest-ledger is a separate Horizon/RPC concept; this signal
   is contract-local only.
3. The signal is readable **while paused**, so a paused registry can still be
   reconciled without first unpausing.

### Resuming after downtime or missed events

If an indexer stops or falls behind (RPC outage, worker crash, paused
maintenance window), resume from its persisted **watermark** rather than from
the current chain head:

1. Read `last = get_last_event_ledger()`. It is read-only and works while
   paused, so no admin key or unpause is needed to inspect the backlog.
2. If `watermark < last`, backfill
   `getEvents(startLedger=watermark+1, endLedger=last)` and apply events in
   delivery order. Persist the new watermark in the same database transaction
   that records the events.
3. If `watermark == last`, the indexer has applied every ledger that could
   contain a contract event. Do not advance the watermark past `last` without
   fetching — read-only calls between events do not move the cursor, and
   skipping ahead would silently drop missed events.
4. Only then resume the normal live polling loop. `pause` and `unpause`
   themselves emit events and advance the cursor; reconcile those through the
   same watermark path without unpausing the contract.

Never reset the watermark to `last` as a shortcut for clearing a backlog:
events between the old watermark and `last` would be lost. Replay remains
idempotent (see the idempotency table above), so re-fetching a range after a
crash is safe.

### Constraints and limitations

- The value is a ledger **sequence**, not a timestamp. Compare it against the
  `ledgerSeq` field in Horizon event envelopes, not the `timestamp` in event
  payloads.
- The contract cannot read its own Horizon latest-ledger. A gap of
  `latest_horizon_ledger - last_event_ledger` ledgers means no contract event
  was emitted in that range — not necessarily that the indexer is current with
  the chain tip.
- For very high-throughput periods, one Horizon `getEvents` call may not return
  all events between `watermark` and `last`; paginate using the Horizon cursor
  as usual.


Issue #135: Horizon/RPC replays and worker retries are normal operating conditions, not
failure modes. An indexer that treats every delivery as new will double-count
registrations or resurrect a contributor after they were removed. This
section is the spec for handling replays, gaps, and duplicate deliveries of
`RegisteredEvent`, `VerifiedEvent`, `VerificationRevokedEvent`, and
`RemovedEvent` without corrupting off-chain state.

### Idempotency key

None of the contract's events carry a sequence number in their payload — see
`src/events.rs`. The payload alone (`github_username`, `stellar_address`,
`timestamp`) is not unique: the same contributor can be registered, removed,
and re-registered, producing multiple `RegisteredEvent`s with the same topic.

The uniqueness comes from the delivery envelope Horizon/RPC attaches to every
event, not from the contract payload. Key every stored event on:

```
(github_username, event_type, ledger_sequence, tx_hash)
```

- `event_type` — the event's topic symbol (`registered_event`,
  `verified_event`, `verification_revoked_event`, `removed_event`, …)
- `ledger_sequence` — the ledger the event was emitted in; also the ordering
  key (see "Out-of-order handling" below)
- `tx_hash` — the transaction hash that emitted it; distinguishes two events
  of the same type for the same username emitted in different transactions
  within the same ledger

`(ledger_sequence, tx_hash)` alone is sufficient to deduplicate a single
delivery; `github_username` and `event_type` are included so a lookup by
contributor doesn't require a join back to raw envelope data.

### Event → action → duplicate handling

| Event | Expected indexer action | Duplicate delivery |
|-------|--------------------------|---------------------|
| `RegisteredEvent` | Upsert `(github_username → stellar_address)`; reset local `verified` to `false` unless a `VerifiedEvent` for the same `(ledger_sequence, tx_hash)` ordering is already applied | No-op — same key already applied, re-applying the same payload is a harmless overwrite |
| `VerifiedEvent` | Set local `verified = true` for `github_username` | No-op if the key was already applied; if `verified` is already `true`, applying it again is still a safe overwrite |
| `VerificationRevokedEvent` | Set local `verified = false` for `github_username` | Same as above — idempotent overwrite |
| `RemovedEvent` | Delete (or tombstone) the local record for `github_username` | No-op if already deleted/tombstoned |

Applying the same event twice is always safe **provided duplicates are
detected by key first** — every action above is a last-write-wins overwrite
on a single field or record, not an increment or counter update. Never
implement indexer-side counters (e.g. "times verified") by counting event
occurrences; use `get_stats()` / `get_public_paginated` reads against the
contract as the source of truth for aggregate counts instead.

### Out-of-order handling

Horizon delivery order is not guaranteed to match ledger order under replay
or catch-up conditions. Two rules keep out-of-order delivery from producing
the wrong final state:

1. **Order by `(ledger_sequence, tx_hash-relative-order)` before applying,
   not by delivery order.** If a `RemovedEvent` and a later `RegisteredEvent`
   for the same username arrive out of order, applying them in delivery order
   instead of ledger order can leave the record deleted when it should exist
   (or vice versa).
2. **Track the last-applied `ledger_sequence` per `github_username`.** Before
   applying an event, compare its `ledger_sequence` to the last one recorded
   for that username. If the incoming event is older, it is a gap-fill or a
   late replay of something already superseded — record it for audit purposes
   but do not let it overwrite newer state.

For gaps (a missing ledger range in the delivery stream), reconcile against
on-chain state directly rather than waiting for the missing event: call
`get_public_paginated` (or `get_address` for a single username) and treat its
result as authoritative. The event stream is a change-notification
optimization; the contract's own storage is always the ground truth.

### Example: duplicate delivery fixture

```json
{
  "event_type": "verified_event",
  "github_username": "octocat",
  "stellar_address": "GABCDEF...",
  "timestamp": 1732800000,
  "ledger_sequence": 1000042,
  "tx_hash": "a1b2c3..."
}
```

A replay test in the sibling indexer repo applies this record twice and
asserts the local `verified` flag is `true` exactly once — i.e. the second
apply is detected as a duplicate by `(ledger_sequence, tx_hash)` and produces
no state change, no duplicate row, and no double count in any aggregate.

### Stable event ID (Issue #283)

The composite key above is fine for a relational store but awkward to pass
around as one value. Consumers that want a single opaque id per event should
derive it deterministically from the delivery envelope:

```
event_id = "{network_id}:{contract_id}:{ledger_sequence}:{tx_hash}:{event_index}"
```

- `network_id` — lower-hex SHA-256 of the network passphrase (same value as
  `domain.network_id`, see [EVENT_INDEXING.md](EVENT_INDEXING.md#event-domain-separation-issue-226)).
- `contract_id` — the emitting contract's `C...` address (`domain.contract_id`).
- `ledger_sequence` — ledger the event was emitted in.
- `tx_hash` — hex transaction hash that emitted it.
- `event_index` — zero-based position of this event within that transaction's
  event list. Required because one `batch_verify` / `batch_remove` transaction
  emits many events with the same topic in the same ledger.

**Algorithm for a consumer:**

1. On each delivery, compute `event_id`.
2. If `event_id` is already in the applied-set, drop the delivery — it is a
   reconnect replay, a catch-up re-read, or a worker retry. Do nothing else.
3. Otherwise apply the event (a last-write-wins field/record update, never an
   increment — see the table above), then record `event_id` in the applied-set.
4. A full re-sync of the entire stream is therefore a no-op once every id has
   been seen.

**Uniqueness scope: one contract instance on one network.** `network_id` and
`contract_id` are baked into the id, so it never collides across a redeploy or
another network — an upgrade re-emitting history, or a testnet stream leaking
into a public-network table, both produce ids that do not match anything in the
target store. Consumers that prefer a fixed-width id may hash the string
(e.g. SHA-256) — the hash inherits the same uniqueness scope.

A language-neutral fixture of replayed deliveries and the expected end state
lives at
[`tests/testdata/event_replay_fixture.json`](../tests/testdata/event_replay_fixture.json);
`tests/event_replay.rs` (`cargo test event`) applies it through a reference
consumer and asserts the stream is replay-safe.


### Index generation replay parity (Issue #850)

In addition to the `#[contractevent]` catalogue, the replay suite covers the
`index_generation_bumped_event` payload (`previous_generation`,
`new_generation`, `reason`) via
`tests/testdata/index_generation_bumped_fixture.json`. An exact reconnect
replay is deduplicated by the RPC envelope; a non-advancing generation or an
empty reason is rejected. Consumers must reset any cursor whose embedded
generation differs from `new_generation`, otherwise Wave exports can drift
after a removal.

### Full contract-event replay coverage (Issue #598)

The [Rust replay test](../tests/event_replay.rs) and
[language-neutral fixture](../tests/testdata/event_replay_fixture.json)
cover all 35 `#[contractevent]` structures declared in
[`src/events.rs`](../src/events.rs). Each type has a unique delivery envelope
and an exact replay. The original registration/verification scenario is preserved.
The test compares **ordered event types and event IDs** against JSON and checks
that its complete type catalogue equals the source declarations, preventing
quiet fixture drift when a new event is added.

Event types covered:

`registered_event`, `bot_status_changed_event`, `removed_event`, `verified_event`, `verification_revoked_event`, `upgraded_event`, `paused_event`, `unpaused_event`, `emergency_paused_event`, `emergency_cleared_event`, `guardian_changed_event`, `role_grant_pending_event`, `role_grant_cancelled_event`, `renamed_event`, `rotation_requested_event`, `rotation_executed_event`, `rotation_cancelled_event`, `wasm_staged_event`, `upgrade_attested_event`, `attestation_cleared_event`, `role_granted_event`, `role_revoked_event`, `batch_remove_proposed_event`, `batch_remove_executed_event`, `batch_remove_cancelled_event`, `challenge_started_event`, `challenge_cancelled_event`, `challenge_completed_event`, `staged_wasm_cleared_event`, `upgrade_proposed_event`, `upgrade_approved_event`, `upgrade_proposal_executed_event`, `upgrade_proposal_cancelled_event`, `verification_configured_event`, `audit_config_changed_event`.

For a direct read of the bot flag, use the permissionless
`get_bot_status(github_username)` entrypoint; it returns `NotRegistered` for a
missing record and remains available while paused. This avoids inferring status
from event history.

Events without `github_username` (upgrade hashes, roles, proposals, guardians,
audit configuration) use their own payload subject in real indexers. Dedupe
**must not** key on that subject: it keys solely on the network, contract,
ledger, transaction, and event index envelope above. Multiple events in one
ledger or transaction remain unique through `event_index`, including batch
remove proposals and executions. A repeated upgrade delivery is not a new
upgrade simply because an indexer reconnects. The reference consumer records
non-registry event application counts, rather than pretending all payloads
change the registry's username/address state.

See [ABI.md — Events](ABI.md#events) for the full topic/payload reference per
event type.

---

## Pending Re-verification (Issue #208)

When a contributor who was previously **verified** re-registers to a **different
Stellar address**, the contract:

1. Clears their `verified` flag and decrements the verified count.
2. Sets a `pending_reverify` flag for that username in persistent storage.

This flag signals that a new off-chain GitHub identity check is required — the
new Stellar address has not yet been linked to the GitHub account.

### Reading pending-reverify state

There is exactly **one** exported read endpoint (Issue #866):
One public read endpoint exposes this flag (no auth required, works while paused):

```text
get_pending_reverify(offset: u32, limit: u32) -> Result<Vec<String>, ContractError>
```

There is **no** public single-username `bool` query. Per-username flag access
is a crate-internal storage helper (`src/storage.rs`), not part of the ABI — see
[ABI.md § get_pending_reverify](ABI.md#get_pending_reverifyoffset-u32-limit-u32---resultvecstring-contracterror).
The contract also exports a clamping variant, `get_pending_reverify_page`
(Issue #208), described [below](#clamping-variant-get_pending_reverify_page-issues-208-1077);
dashboards should prefer the strict `get_pending_reverify` read.

| Behavior | Contract semantics |
|---|---|
| Auth / pause | None required; read succeeds while paused |
| Output | Sparse `Vec<String>` of canonical (lower-case ASCII) usernames with the flag set |
| `limit == 0` | Uses `DEFAULT_PAGE_LIMIT` (20) |
| `limit > 100` | `Err(InvalidBatchSize)` (code 14) — rejected, not clamped like export pages |
| Empty page | Usernames never registered, removed, or re-verified simply do not appear |
| Uninitialized | `Err(NotInitialized)` (code 2) — do not mistake a wrong ID/network for an empty queue |
| Termination | Advance `offset` by `limit` until `offset >= get_stats().total` |

### Consumer flow for pending reverify pages (Issue #866)
| `get_pending_reverify(offset, limit)` | Paginated scan — returns `Vec<String>` of usernames with the flag set |

This is the pending-reverify entry point listed in `docs/abi.json`; there is no
`get_pending_reverify(github_username) -> bool`. (The clamping
`get_pending_reverify_page` variant below is exported by the contract but is not
the documented dashboard read.)
To check a single username, scan the pages and compare canonical (ASCII
lowercase) usernames locally. The response contains **usernames only** — no
Stellar addresses or other sensitive data. A username is absent from the pages
when it was never registered, was removed, or had its flag cleared after
successful re-verification.

The list is public by design, so public dashboards should show counts only and
keep usernames behind SSO/ACL; see
[SECURITY.md § Public pending re-verification listings](SECURITY.md#public-pending-re-verification-listings-issue-860).

```text
offset = 0
while offset < get_stats().total:
    names = get_pending_reverify(offset, 50)   # 20 default when limit == 0
    queue(names)                               # sparse: often empty before the end
    offset += 50
```

Pages contain only canonical usernames; match them to dashboard records with
the same canonical fold (ASCII lower-case, homoglyphs rejected at registration).
There is no `next_cursor` / `has_more`: this is offset arithmetic over the flat
registry index, bounded to `limit` entries per call.

**Indexer polling alternative:** Because there is no dedicated event, run a
full reconciliation on a timer even if lifecycle events are also consumed. For
example, poll every five minutes (choose the interval for the required freshness
and available RPC budget). At the start of each sweep, read `get_stats().total`
and `get_health_probes().index_gen`; scan from offset zero with a limit of 100,
advancing by 100 until the offset reaches the total. Do not stop at an empty
page, since matches are sparse. If `index_gen` changes during the scan, discard
the partial set and restart at offset zero. Only reconcile the mirrored pending
set after a complete sweep. A successful page has the shape
`["alice", "octocat"]` and contains usernames only.

Treat polling errors as errors, not an empty result: `NotInitialized` (code 2)
means verify the contract ID and initialization; `InvalidBatchSize` (code 14)
means use a limit no greater than 100; `NetworkMismatch` (code 30) means point
the client at the matching network. Correct the cause before retrying. The
subgraph polling example is in
[`docs/subgraph/README.md`](subgraph/README.md#sync-flow--caveats).

**Event hooks** (there is no dedicated pending-reverify event; use these to
invalidate a local mirror, then reconcile with the page API):

| Event | Consumer action |
|---|---|
| `registered_event` | If the username was previously verified and the address changed, expect a flag. The event carries only the **new** address, so compare against the locally mirrored prior address or `get_public_paginated`. |
| `verified_event` / `batch_verify` | Clear the local flag; the contract removes the `pend_rev` key. |
| `removed_event` | Drop the local flag; removal clears it on-chain. |
| `renamed_event` | Move the local flag from `old_username` to `new_username` (topics include both names and `verification_cleared`). |
| `rotation_executed_event` | Set the flag for verified usernames whose address rotated. |

Topic symbols and payloads are listed in
[EVENT_INDEXING.md § Topic classification](EVENT_INDEXING.md#topic-classification).

Automated proof: `cargo test --test dashboard_pending_reverify` (sparse two-page
walk, pause exemption, clear-on-verify, `InvalidBatchSize`, and
`NotInitialized`).
1. **On `RegisteredEvent`** where the old and new `stellar_address` differ, check
   the `get_pending_reverify` pages for that username to confirm the flag was set. Queue the
   contributor for a re-verification workflow.
2. **On `VerifiedEvent`**, the flag is cleared automatically — no additional call needed.
3. **Periodic reconciliation**: Call `get_pending_reverify(0, 100)` and advance the
   offset until the queue is drained. This is cheaper than scanning all
   registrations individually and is authoritative. Restrict the username list
   to internal tooling; public views should show aggregate counts.

### Clamping variant: `get_pending_reverify_page` (Issues #208, #1077)

```text
get_pending_reverify_page(offset: u32, limit: u32) -> Result<Vec<String>, ContractError>
```

Same flag, same public-but-sensitive username output, but different `limit`
handling from `get_pending_reverify`:

| Behavior | `get_pending_reverify_page` semantics |
|---|---|
| Auth / pause | None required; works while paused **and** while emergency-paused |
| Output | Only usernames with the pending-reverify flag, in registry index order; unflagged, verified-in-place and re-verified names never appear |
| `limit > 100` | **Clamped** to `MAX_PAGE_LIMIT` (`100`), including `u32::MAX` — never `InvalidBatchSize` |
| `limit == 0` | Empty page (no default page size) |
| `offset >= get_stats().total` | Empty page, never an error (also for `u32::MAX`) |
| Repeated calls | Identical page; the read changes no state |
| Uninitialized | `Err(NotInitialized)` (code 2) |
| Wrong network | `Err(NetworkMismatch)` (code 30) — point the client at the matching network |

Proof through the generated contract client (`page_client_*` tests):

```bash
cargo test --test dashboard_pending_reverify page_client
```

### Relationship to verification flow

```
register(new_address)          →  pending_reverify = true
verify(username)               →  pending_reverify cleared (flag removed)
remove(username)               →  record deleted (flag irrelevant)
```

The flag is **write-once per address-change cycle** — re-calling `register`
with the same new address (e.g. to extend TTL) does not re-set the flag if
it was already cleared by `verify`.

---

## GDPR Data Export & Erasure

To assist with privacy and GDPR compliance, the contract provides hooks and patterns for exporter/erasure processes.

### 1. Data Inventory (On-chain Fields)
The following fields are stored for each contributor within `ContributorRecord` in persistent storage:
- `stellar_address` (`Address`): The registered Stellar G-address.
- `registered_at` (`u64`): Ledger timestamp of the registration/update.
- `verified` (`bool`): Boolean indicating if the off-chain check was completed.
- `is_bot` (`bool`): Boolean indicating whether this record represents a bot/CI account.

**Privacy & Dashboard Sync Note:** The dashboard and indexer sync logic should read the `is_bot` flag and exclude any records where `is_bot == true` from general dashboard statistics and human contributor readiness calculations. No personal identifiable information (PII) such as email, phone, name, or GitHub profile link is stored on-chain.

### 2. GDPR Export Hook
Integrators can retrieve a user's on-chain dataset via `get_address`:
```bash
stellar contract invoke \
  --id $CONTRACT_ID \
  --source-account deployer \
  --network testnet \
  -- get_address --github-username <username>
```

Admins can perform full or chunked exports to back up the registry state for backups or migration audits:
- **Full Export**: `get_all_registered` (Admin-only)
- **Paginated Export**: `get_registered_paginated(cursor, limit)` (Admin-only, retrieves records as a JSON bundle)

### 3. Right to Erasure (Deletion Hook)
To fulfill erasure requests under GDPR, the registrant or the admin can invoke the `remove` function:
```bash
stellar contract invoke \
  --id $CONTRACT_ID \
  --source-account registrant-or-admin \
  --network testnet \
  --send=yes \
  -- remove --caller <caller_address> --github-username <username>
```
Calling `remove`:
- Deletes the `ContributorRecord` from persistent storage.
- Cleans up the username from the index list chunks.
- Decrements the active registration counter and verified counter (if verified).
- Emits a `RemovedEvent`.

---

## Dual-index audit: public pagination and instance-storage scans (archival note)

The registry maintains **two** parallel username indexes (`storage.rs`):

1. **Legacy flat index** (`INDEX_KEY`) — a single `Vec<String>` in
   **instance** storage. Every username ever added lives in one entry.
2. **Chunked index** (`CHUNK_KEY`, 50 usernames per chunk, Issue #2) — split
   across many **persistent** storage entries specifically so no single
   storage entry grows unbounded with the registry.

### Audit finding

Before this fix, both `get_registered_paginated` (admin) and
`get_public_paginated` (public, unauthenticated, available even while
paused) resolved through the same internal helper,
`get_registered_paginated_internal`, which calls `get_index(env)` —
deserializing the **entire flat instance-storage index** on every single
call, then slicing out the requested `[offset, limit)` window in memory.
That is an instance scan: its cost scales with total registry size
regardless of how small a page is requested, which is precisely the
failure mode the chunked index was introduced to avoid.

`get_public_paginated` is the higher-risk half of that shared path — it
takes no auth and stays callable during a pause, so anyone can trigger the
full-index deserialization on every dashboard/indexer poll.

### Fix

`get_public_paginated` now reads from a new `get_public_paginated_internal`
(`storage.rs`), which walks only the **persistent chunks** needed to cover
the requested page and never touches `INDEX_KEY`. It:

- Uses the identical opaque cursor encoding and index-generation
  invalidation as the admin path (`decode_cursor`/`encode_cursor`), so a
  cursor minted by either endpoint decodes correctly on the other —
  callers do not need to know which path issued a cursor.
- Leaves `get_registered_paginated` (admin, already access-gated and far
  lower call volume) on the existing flat-index path unchanged.

**Confirmed by audit:** no other public/unauthenticated read path performs
a flat-index or full-registry scan. `has_record`, `get_address`, and
`get_address_if_verified` key directly on `(REG_KEY, github_username)` and
never touch either index. `get_pending_reverify(offset, limit)` is the
exception among name-based reads: it scans at most `limit` entries of the flat
instance index (`INDEX_KEY`) and filters them by the advisory
`(PENDING_REVERIFY_KEY, canon(username))` flag key; it never scans the chunked
index used by `get_public_paginated`. `get_all_registered` and
`get_registered_paginated` are admin-gated exports, not public reads, and are
out of scope for this audit.

### What this means for indexers

No behavior change is required on the consumer side — `get_public_paginated`'s
request/response shape, cursor semantics, and pause-availability are
unchanged. This note exists so a future audit of read-path costs can
confirm the public path stays chunk-backed rather than regressing back to
an instance-storage scan.

---

## Health probes for dashboards (Issue #756)

Status panels should call `get_health` (full snapshot). Uptime checks and alert
rules should call `get_health_probes`, which never errors, so any failure is
RPC or infra rather than contract state. Re-sync cached registry views when
`index_gen` changes, the same trigger as an invalidated cursor. Suggested
probe cadence, error semantics and alert thresholds:
[CONTRACT_HEALTH.md → Choosing a probe & alert SLOs](CONTRACT_HEALTH.md#choosing-a-probe--alert-slos-issue-756).

### Cursor restart after an index generation bump

An index-generation bump is the registry-index equivalent of a desynchronization
signal. It happens after a successful removal (including batch removals and
challenge/completion removals) and after a rename removes the old index entry;
it **does not** cause a separate `IndexGenerationBumpedEvent` to be emitted.
Observe it by polling `get_health_probes().index_gen` and by comparing the
post-removal value with the last probe value. A stale paginated-export cursor
then fails with `ContractError::InvalidCursor` (`invalid cursor`) instead of
being allowed to resume at a shifted offset.

Operators and dashboards must follow this exact recovery sequence:

1. **Pause writes to the export mirror.** Stop issuing or retaining
   `get_registered_paginated` / `get_public_paginated` cursors; do not retry the
   same `cursor` and `limit` pair after an observed bump.
2. **Record the new generation.** Read `get_health_probes().index_gen` again
   after the removal transaction has reached finality and save
   `old_index_gen -> new_index_gen` in the operator/recovery log.
3. **Drop the contract pagination cursor.** Delete the persisted
   `next_cursor`/page-position for the affected dashboard or indexer run. Do
   not also reset a valid Horizon/RPC event cursor unless it is pruned or
   rejected: event delivery is independent and the same event is replay-safe.
4. **Restart pages from `None`** (the CLI represents this as no `--cursor`,
   or `cursor: null` in a JSON-RPC client). Fetch pages with the same bounded
   `limit`, and replace or upsert each returned `(username, record)` row.
5. **Commit the cursor only after the page is applied.** Persist
   `page.next_cursor`/`has_more` together with the database transaction, then
   repeat until `has_more == false` and `next_cursor == null`.
6. **Verify removal event fields.** For every `removed_event`, confirm the
   first topic is `github_username`, and verify the data fields
   `stellar_address`, `timestamp`, and `domain`. Apply it idempotently by
   deleting/tombstoning that username. A missing or malformed required field
   is an ingestion failure; do not silently mark the registry fully resynced.

If a stale cursor is used, restart at `cursor = None` immediately; replaying
the registry page is safe because the restart upserts complete records and
separately applied `RemovedEvent` deliveries delete/tombstone the same username.
Do not call an empty result or a short first page proof of completion—trust
`has_more` and `next_cursor`, and continue to the final empty tail state.

## RBAC mirror: role holders (Issue #228)

Dashboards mirror who holds which role with two reads, both read-only, no
auth, and available while paused:

- `get_role_holder_count()` — the length of the role enumeration index.
- `get_role_holders(offset, limit)` — one page of `(address, role)` pairs in
  grant order (oldest first; the admin is included).

| Input / situation | Behaviour |
|-------------------|-----------|
| `limit = 0` | Uses the cap, `MAX_ROLE_PAGE_LIMIT` (50) |
| `limit > 50` | Clamped to 50 |
| `offset >= get_role_holder_count()` | Empty page, never an error |
| Re-grant to an address already in the index | Count unchanged, no duplicate row |
| `remove_role` | Count decreases by one; idempotent on a second call |
| Grant **expired** (lazy expiry) | Still counted until `remove_role`; **skipped** by `get_role_holders` |

Walk pages by advancing `offset` by the requested window (not by the number of
rows returned) until `offset >= get_role_holder_count()`. With no expired
grants, the rows returned equal `get_role_holder_count()`; when they differ,
the gap is exactly the number of lapsed grants awaiting `remove_role` — treat
that as "expired, needs cleanup", not as drift. Any other mismatch, or a row
for an address the mirror does not know, is real drift: re-sync from offset 0.
A `remove_role` compacts the index and shifts later offsets down, so restart
the walk if one lands mid-sync. Covered by `tests/role_holder_paging.rs`
(`cargo test --test role_holder_paging`).

## Event topic classification (Issue #399)

`scripts/event_indexer.sh` is the reference indexer for this guide. Beyond
tailing events into JSONL with a resume cursor, it labels each event so a
dashboard can group and filter without decoding XDR:

| Field | Meaning |
|-------|---------|
| `topic_symbol` | Decoded first topic, e.g. `verification_revoked_event` |
| `event_kind` | Stable short name, e.g. `verification_revoked` |
| `category` | `registry`, `attest`, `challenge`, `role`, `admin`, `upgrade`, or `batch` |

`#[contractevent]` derives the first topic from the struct name in snake_case,
so every `pub struct FooEvent` in `src/events.rs` emits topic `foo_event`. The
indexer's `TOPIC_TABLE` maps those symbols to the fields above.

**An unrecognised topic is labelled `unknown` and still recorded.** An indexer
pointed at a contract newer than itself must not drop events it cannot name —
that would lose the stream exactly when an operator needs it. Treat a rising
count of `event_kind == "unknown"` as the signal that the indexer is behind the
contract, and update `TOPIC_TABLE`.

`scripts/check_event_topics.sh` (run in CI) fails if the table and
`src/events.rs` disagree, and replays the canned sample twice to assert the
resume path appends nothing the second time.

See [scripts/README.md](../scripts/README.md#topic-classification-issue-399)
for the full field reference and local verification steps.

## Contract invocation error buckets

When an invocation fails, decode the `ContractError` numeric code with the
catalog and category table in [ABI.md](ABI.md#contracterror-u32-discriminant).
Dashboards should bucket by `ErrorCategory` (`Auth`, `Retry`, or `Fatal`), not
by matching the display string:

- `Retry`: schedule a bounded retry with backoff, only where repeating the
  transaction is safe.
- `Auth`: stop retries with the same signer and request action from an
  authorized key holder.
- `Fatal`: stop automatic retries and show the error code, variant, and
  display text so the caller/operator can correct the request or state.

The exact per-variant grouping is maintained in `src/error.rs` and documented
in the linked ABI catalog. In particular, do not automatically reclassify
`Paused` or `AttestationRequired` as retryable based on their wording; both are
currently categorized as `Fatal`. `tests/contract_error_codes.rs` checks the
documented buckets and snapshots every `Display` string against the code.
