//! Integration tests for WASM attestation cleanup (Issue #1006).
//!
//! Covers:
//! - clear_staged removes pending attestation (cancel path) so stale attestation
//!   cannot approve a different WASM later
//! - clear_attestation on absent attestation is a no-op
//! - attestation can be re-recorded after cleanup

#![cfg(test)]

use soroban_sdk::{testutils::Address as _, testutils::Ledger as _, Address, BytesN, Env};
use trustbridge_contract::{TrustBridgeContract, TrustBridgeContractClient};

fn hash(env: &Env, b: u8) -> BytesN<32> {
    BytesN::from_array(env, &[b; 32])
}

fn setup(env: &Env) -> (Address, TrustBridgeContractClient<'_>) {
    let admin = Address::generate(env);
    let contract_id = env.register(TrustBridgeContract, ());
    let client = TrustBridgeContractClient::new(env, &contract_id);
    env.mock_all_auths();
    client.initialize(&admin);
    (admin, client)
}

#[test]
fn clear_staged_removes_attestation_after_cancel() {
    let env = Env::default();
    let (admin, client) = setup(&env);
    env.mock_all_auths();
    env.ledger().with_mut(|l| l.timestamp = 1_000);

    let h = hash(&env, 0xAA);
    client.stage_wasm(&admin, &h);
    client.attest_upgrade(&h, &5_000);
    assert!(client.get_attestation().is_some());
    assert!(client.get_staged().is_some());

    client.clear_staged(&admin);

    assert!(client.get_staged().is_none());
    assert!(
        client.get_attestation().is_none(),
        "attestation must be removed on clear_staged (cancel path)"
    );

    // Absent/no-op cleanup path: clearing again is safe and leaves no attestation.
    client.clear_attestation();
    assert!(client.get_attestation().is_none());
}

#[test]
fn clear_attestation_absent_is_noop() {
    let env = Env::default();
    let (_admin, client) = setup(&env);
    env.mock_all_auths();
    assert!(client.get_attestation().is_none());
    client.clear_attestation(); // no-op
    client.clear_attestation(); // still no-op
    assert!(client.get_attestation().is_none());
}

#[test]
fn attestation_can_be_replaced_after_cleanup() {
    let env = Env::default();
    let (_admin, client) = setup(&env);
    env.mock_all_auths();
    env.ledger().with_mut(|l| l.timestamp = 1_000);

    let old = hash(&env, 0x11);
    let new = hash(&env, 0x22);
    client.attest_upgrade(&old, &5_000);
    assert_eq!(client.get_attestation().unwrap().wasm_hash, old);

    client.clear_attestation();
    assert!(client.get_attestation().is_none());

    client.attest_upgrade(&new, &5_000);
    assert_eq!(client.get_attestation().unwrap().wasm_hash, new);
}
