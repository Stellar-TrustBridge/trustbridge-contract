/** Decode the Rust-generated get_address simulation golden with the JS SDK. */
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { Address, xdr } from '@stellar/stellar-sdk';

const fixturePath = fileURLToPath(
  new URL('../tests/testdata/bindings/get_address_simulate.v1.json', import.meta.url)
);
const fixture = JSON.parse(readFileSync(fixturePath, 'utf8'));

function decodeRecord(encoded) {
  const value = xdr.ScVal.fromXDR(encoded, 'base64');
  if (value.switch().name === 'scvVoid') return null;

  assert.equal(value.switch().name, 'scvMap');
  const fields = Object.fromEntries(value.value().map((entry) => {
    assert.equal(entry.key().switch().name, 'scvSymbol');
    const key = entry.key().value().toString();
    const field = entry.val();
    const type = field.switch().name;
    if (type === 'scvAddress') return [key, Address.fromScAddress(field.value()).toString()];
    if (type === 'scvU32' || type === 'scvBool') return [key, field.value()];
    throw new Error(`Unexpected XDR type for ${key}: ${type}`);
  }));
  return fields;
}

assert.equal(fixture.function, 'get_address');
assert.equal(fixture.version, 1);
assert.deepEqual(
  fixture.cases.map(({ name }) => name).sort(),
  ['not_registered', 'registered']
);

for (const { name, retval_xdr, decoded } of fixture.cases) {
  test(`Rust get_address XDR: ${name}`, () => {
    assert.deepEqual(decodeRecord(retval_xdr), decoded);
  });
}

/**
 * Issue #599: Rust-emitted upgrade, RBAC and multisig event data XDR.
 * The metadata is a fixture envelope; ledger_hint is NOT an event data field.
 */
const eventFixtureNames = [
  'admin_transfer_proposed_event',
  'admin_transfer_cancelled_event',
  'admin_transfer_executed_event',
  'upgraded_event',
  'role_granted_event',
  'role_revoked_event',
  'upgrade_proposed_event',
  'upgrade_approved_event',
  'upgrade_proposal_executed_event',
  'upgrade_proposal_cancelled_event',
  // Issue #1068: pause, emergency and guardian lifecycle events.
  'paused_event',
  'unpaused_event',
  'emergency_paused_event',
  'emergency_cleared_event',
  'guardian_changed_event',
  // Issue #1067: verification and bot-status lifecycle events.
  'verified_event',
  'verification_revoked_event',
  'verification_configured_event',
  'bot_status_changed_event',
  // Issue #1066: registration lifecycle events.
  'registered_event',
  'removed_event',
  'renamed_event',
];

function decodeEventData(base64) {
  const value = xdr.ScVal.fromXDR(base64.trim(), 'base64');
  assert.equal(value.switch().name, 'scvMap');
  return Object.fromEntries(value.value().map((entry) => {
    assert.equal(entry.key().switch().name, 'scvSymbol');
    const name = entry.key().value().toString();
    const field = entry.val();
    return [name, field.switch().name];
  }));
}

for (const name of eventFixtureNames) {
  test(`Rust event XDR: ${name}`, () => {
    const root = new URL('./fixtures/', import.meta.url);
    const encoded = readFileSync(new URL(`${name}.xdr`, root), 'utf8');
    const meta = JSON.parse(readFileSync(new URL(`${name}.meta.json`, root), 'utf8'));
    assert.equal(meta.fixture_version, 1);
    assert.equal(meta.event_kind, name.replace(/_event$/, ''));
    assert.ok(Number.isInteger(meta.ledger_hint) && meta.ledger_hint > 0);
    const fields = decodeEventData(encoded);
    assert.equal(fields.timestamp, 'scvU64');
    if (name === 'admin_transfer_proposed_event') {
      assert.equal(fields.new_admin, undefined); // #[topic] field
      assert.equal(fields.proposed_by, 'scvAddress');
      assert.equal(fields.executable_at, 'scvU64');
    } else if (name === 'admin_transfer_cancelled_event') {
      assert.equal(fields.cancelled_by, undefined); // #[topic] field
    } else if (name === 'admin_transfer_executed_event') {
      assert.equal(fields.new_admin, undefined); // #[topic] field
      assert.equal(fields.previous_admin, 'scvAddress');
    } else if (name === 'upgraded_event') {
      assert.equal(fields.new_wasm_hash, undefined); // #[topic] field
      assert.equal(fields.domain, 'scvMap');
    } else if (name.startsWith('role_')) {
      assert.equal(fields.address, undefined); // #[topic] field
      assert.equal(fields.admin, 'scvAddress');
      if (name === 'role_granted_event') assert.equal(fields.role, 'scvU32');
    } else if (name === 'guardian_changed_event') {
      assert.equal(fields.guardian, undefined); // #[topic] field
      assert.equal(fields.admin, 'scvAddress');
    } else if (name.startsWith('paused_') || name.startsWith('unpaused_')
      || name.startsWith('emergency_')) {
      assert.equal(fields.admin, undefined); // #[topic] field
      assert.equal(fields.domain, 'scvMap');
      if (name !== 'emergency_cleared_event') assert.equal(fields.reason_code, 'scvU32');
      else assert.equal(fields.reason_code, undefined);
    } else if (name === 'verified_event') {
      assert.equal(fields.github_username, undefined); // #[topic] field
      assert.equal(fields.stellar_address, 'scvAddress');
      assert.equal(fields.domain, 'scvMap');
    } else if (name === 'verification_revoked_event') {
      assert.equal(fields.github_username, undefined); // #[topic] field
      assert.equal(fields.stellar_address, 'scvAddress');
      assert.equal(fields.reason_code, 'scvU32');
      assert.equal(fields.domain, 'scvMap');
    } else if (name === 'verification_configured_event') {
      assert.equal(fields.admin, undefined); // #[topic] field
      assert.equal(fields.attestation, 'scvSymbol');
      assert.equal(fields.expires_in, 'scvU64');
      assert.equal(fields.threshold, 'scvU32');
    } else if (name === 'bot_status_changed_event') {
      assert.equal(fields.github_username, undefined); // #[topic] field
      assert.equal(fields.is_bot, 'scvBool');
      assert.equal(fields.actor, 'scvAddress');
      assert.equal(fields.domain, 'scvMap');
    } else if (name === 'registered_event') {
      assert.equal(fields.github_username, undefined); // #[topic] field
      assert.equal(fields.stellar_address, 'scvAddress');
      assert.equal(fields.sponsor, 'scvAddress');
      assert.equal(fields.domain, 'scvMap');
    } else if (name === 'removed_event') {
      assert.equal(fields.github_username, undefined); // #[topic] field
      assert.equal(fields.stellar_address, 'scvAddress');
      assert.equal(fields.domain, 'scvMap');
    } else if (name === 'renamed_event') {
      assert.equal(fields.old_username, undefined); // #[topic] field
      assert.equal(fields.new_username, undefined); // #[topic] field
      assert.equal(fields.stellar_address, 'scvAddress');
      assert.equal(fields.verification_cleared, 'scvBool');
    } else {
      assert.equal(fields.proposal_id, undefined); // #[topic] field
      if (name === 'upgrade_approved_event' || name === 'upgrade_proposal_executed_event') {
        assert.equal(fields.approval_count, 'scvU32');
      }
    }
  });
}

/**
 * Issues #1069, #1070, #1071, #1072: exact differential fixtures for the
 * address rotation, pending role grant, challenge, staged WASM, attestation,
 * oracle allowlist and audit config events.
 *
 * Unlike the type-only checks above, these fixtures carry a `fields` object in
 * their `.meta.json` with the exact decoded value of every data field. The
 * schema below pins the XDR type of each field (so a u32 -> u64 change is
 * caught even when the value would still compare equal) and lists the
 * `#[topic]` fields that must NOT appear in the data map.
 */
const DOMAIN_SCHEMA = {
  contract_id: 'scvAddress',
  contract_version: ['scvU32', 'scvU32', 'scvU32'],
  domain_version: 'scvU32',
  network_id: 'scvBytes',
};

const exactEventSchemas = {
  // Issue #1069: address rotation lifecycle.
  rotation_requested_event: {
    topics: ['github_username'],
    fields: {
      current_address: 'scvAddress',
      new_address: 'scvAddress',
      executable_at: 'scvU64',
      timestamp: 'scvU64',
    },
  },
  rotation_executed_event: {
    topics: ['github_username'],
    fields: { old_address: 'scvAddress', new_address: 'scvAddress', timestamp: 'scvU64' },
  },
  rotation_cancelled_event: {
    topics: ['github_username'],
    fields: { cancelled_by: 'scvAddress', timestamp: 'scvU64' },
  },
  // Issue #1070: pending role grant lifecycle.
  role_grant_pending_event: {
    topics: ['address'],
    fields: { role: 'scvU32', admin: 'scvAddress', activate_at: 'scvU64', timestamp: 'scvU64' },
  },
  role_grant_cancelled_event: {
    topics: ['address'],
    fields: { admin: 'scvAddress', timestamp: 'scvU64' },
  },
  // Issue #1071: challenge lifecycle.
  challenge_started_event: {
    topics: ['github_username'],
    fields: {
      challenged_by: 'scvAddress',
      resolve_after: 'scvU64',
      timestamp: 'scvU64',
      domain: DOMAIN_SCHEMA,
    },
  },
  challenge_cancelled_event: {
    topics: ['github_username'],
    fields: { cancelled_by: 'scvAddress', timestamp: 'scvU64', domain: DOMAIN_SCHEMA },
  },
  challenge_completed_event: {
    topics: ['github_username'],
    fields: { completed_by: 'scvAddress', timestamp: 'scvU64', domain: DOMAIN_SCHEMA },
  },
  // Issue #1072: staged WASM, attestation, oracle allowlist and audit config.
  wasm_staged_event: {
    topics: ['wasm_hash'],
    fields: { staged_by: 'scvAddress', timestamp: 'scvU64' },
  },
  staged_wasm_cleared_event: {
    topics: ['wasm_hash'],
    fields: { cleared_by: 'scvAddress', timestamp: 'scvU64' },
  },
  upgrade_attested_event: {
    topics: ['wasm_hash'],
    fields: { expires_at: 'scvU64', timestamp: 'scvU64' },
  },
  attestation_cleared_event: {
    topics: ['wasm_hash'],
    fields: { expires_at: 'scvU64', timestamp: 'scvU64' },
  },
  oracle_allowlist_rotated_event: {
    topics: ['admin'],
    fields: { previous_count: 'scvU32', new_count: 'scvU32', timestamp: 'scvU64' },
  },
  audit_config_changed_event: {
    topics: ['admin'],
    fields: {
      enabled: 'scvBool',
      max_events: 'scvU32',
      log_unauthorized: 'scvBool',
      timestamp: 'scvU64',
    },
  },
};

/** Decode an ScVal into { type, value } where value is JSON-comparable. */
function decodeExact(val) {
  const type = val.switch().name;
  switch (type) {
    case 'scvAddress':
      return { type, value: Address.fromScAddress(val.address()).toString() };
    case 'scvU32':
      return { type, value: val.u32() };
    case 'scvU64': {
      const n = BigInt(val.u64().toString());
      assert.ok(n <= BigInt(Number.MAX_SAFE_INTEGER), `u64 ${n} exceeds JSON-safe range`);
      return { type, value: Number(n) };
    }
    case 'scvBool':
      return { type, value: val.b() };
    case 'scvBytes':
      return { type, value: Buffer.from(val.bytes()).toString('hex') };
    case 'scvVec': {
      const items = (val.vec() ?? []).map(decodeExact);
      return { type: items.map((i) => i.type), value: items.map((i) => i.value) };
    }
    case 'scvMap': {
      const types = {};
      const values = {};
      for (const entry of val.map() ?? []) {
        assert.equal(entry.key().switch().name, 'scvSymbol');
        const key = entry.key().sym().toString();
        assert.ok(!(key in values), `duplicate map key ${key}`);
        const decoded = decodeExact(entry.val());
        types[key] = decoded.type;
        values[key] = decoded.value;
      }
      return { type: types, value: values };
    }
    default:
      throw new Error(`Unexpected XDR type: ${type}`);
  }
}

/**
 * Assert that `encoded` (base64 event data XDR) decodes to exactly the
 * schema types and the `meta.fields` values for fixture `name`. Throws an
 * AssertionError on any type, value, missing/extra field or topic leak.
 */
function assertExactEvent(name, encoded, meta) {
  const schema = exactEventSchemas[name];
  assert.ok(schema, `no schema registered for ${name}`);
  const value = xdr.ScVal.fromXDR(encoded.trim(), 'base64');
  assert.equal(value.switch().name, 'scvMap', `${name}: event data must be an ScMap`);
  const decoded = decodeExact(value);
  for (const topic of schema.topics) {
    assert.equal(decoded.type[topic], undefined, `${name}: #[topic] field ${topic} leaked into data`);
  }
  assert.deepEqual(decoded.type, schema.fields, `${name}: XDR field types drifted`);
  assert.deepEqual(decoded.value, meta.fields, `${name}: decoded values differ from meta`);
  assert.equal(decoded.value.timestamp, meta.timestamp, `${name}: envelope timestamp mismatch`);
}

function readFixture(name) {
  const root = new URL('./fixtures/', import.meta.url);
  return {
    encoded: readFileSync(new URL(`${name}.xdr`, root), 'utf8'),
    meta: JSON.parse(readFileSync(new URL(`${name}.meta.json`, root), 'utf8')),
  };
}

for (const name of Object.keys(exactEventSchemas)) {
  test(`Rust event XDR (exact): ${name}`, () => {
    const { encoded, meta } = readFixture(name);
    assert.equal(meta.fixture_version, 1);
    assert.equal(meta.event_kind, name.replace(/_event$/, ''));
    assert.ok(Number.isInteger(meta.ledger_hint) && meta.ledger_hint > 0);
    assert.equal(typeof meta.fields, 'object');
    assertExactEvent(name, encoded, meta);
  });
}

// Failure paths: the exact checker must reject drifted payloads.

function mutateMap(encoded, mutate) {
  const value = xdr.ScVal.fromXDR(encoded.trim(), 'base64');
  const entries = mutate(value.map());
  return xdr.ScVal.scvMap(entries).toXDR('base64');
}

test('exact event check rejects a field whose XDR type changed (u64 -> u32)', () => {
  const { encoded, meta } = readFixture('rotation_requested_event');
  const drifted = mutateMap(encoded, (entries) => entries.map((entry) => (
    entry.key().sym().toString() === 'executable_at'
      ? new xdr.ScMapEntry({ key: entry.key(), val: xdr.ScVal.scvU32(1700086440) })
      : entry)));
  assert.throws(() => assertExactEvent('rotation_requested_event', drifted, meta), /types drifted/);
});

test('exact event check rejects a missing data field', () => {
  const { encoded, meta } = readFixture('role_grant_pending_event');
  const drifted = mutateMap(encoded, (entries) => entries.filter(
    (entry) => entry.key().sym().toString() !== 'activate_at'));
  assert.throws(() => assertExactEvent('role_grant_pending_event', drifted, meta), /types drifted/);
});

test('exact event check rejects a #[topic] field leaking into the data map', () => {
  const { encoded, meta } = readFixture('challenge_started_event');
  const drifted = mutateMap(encoded, (entries) => [
    ...entries,
    new xdr.ScMapEntry({
      key: xdr.ScVal.scvSymbol('github_username'),
      val: xdr.ScVal.scvString('octocat'),
    }),
  ]);
  assert.throws(() => assertExactEvent('challenge_started_event', drifted, meta), /leaked into data/);
});

test('exact event check rejects swapped address values', () => {
  const { encoded, meta } = readFixture('rotation_executed_event');
  const byKey = Object.fromEntries(xdr.ScVal.fromXDR(encoded.trim(), 'base64').map()
    .map((entry) => [entry.key().sym().toString(), entry.val()]));
  const drifted = mutateMap(encoded, (entries) => entries.map((entry) => {
    const key = entry.key().sym().toString();
    if (key === 'old_address') return new xdr.ScMapEntry({ key: entry.key(), val: byKey.new_address });
    if (key === 'new_address') return new xdr.ScMapEntry({ key: entry.key(), val: byKey.old_address });
    return entry;
  }));
  assert.throws(() => assertExactEvent('rotation_executed_event', drifted, meta), /values differ/);
});

test('exact event check rejects truncated XDR', () => {
  const { encoded, meta } = readFixture('wasm_staged_event');
  const raw = Buffer.from(encoded.trim(), 'base64');
  const truncated = raw.subarray(0, raw.length - 6).toString('base64');
  assert.throws(() => assertExactEvent('wasm_staged_event', truncated, meta));
});
