//! Integration tests for verification timestamp lifecycle (Issue #1007).
//!
//! Proves via public contract behavior:
//! - revoke clears verification so a stale timestamp cannot keep the record "verified"
//! - re-verify after revoke records a fresh timestamp (expiry computed from new time)
//! - re-verify after expiry is allowed and resets the expiry clock
//! - failure paths do not create a verified record/timestamp side effect

#![cfg(test)]

use soroban_sdk::{testutils::Address as _, testutils::Ledger as _, Address, Env, String, Vec};
use trustbridge_contract::{ContractError, TrustBridgeContract, TrustBridgeContractClient};

fn s(env: &Env, v: &str) -> String {
    String::from_str(env, v)
}

fn setup(env: &Env) -> (Address, Address, TrustBridgeContractClient<'_>) {
    let admin = Address::generate(env);
    let user = Address::generate(env);
    let contract_id = env.register(TrustBridgeContract, ());
    let client = TrustBridgeContractClient::new(env, &contract_id);
    env.mock_all_auths();
    client.initialize(&admin);
    (admin, user, client)
}

#[test]
fn revoke_clears_verification_and_reverify_uses_new_timestamp() {
    let env = Env::default();
    let (admin, user, client) = setup(&env);
    env.mock_all_auths();

    env.ledger().with_mut(|l| l.timestamp = 1_000);
    client.register(&s(&env, "alice"), &user, &Vec::new(&env));

    env.ledger().with_mut(|l| l.timestamp = 2_000);
    client.verify(&admin, &s(&env, "alice"));
    let rec = client.get_address(&s(&env, "alice")).unwrap();
    assert!(rec.verified);

    // Revoke clears verified state; timestamp must not remain as an active grant.
    env.ledger().with_mut(|l| l.timestamp = 3_000);
    client.revoke_verification(&admin, &s(&env, "alice"), &5);
    let rec = client.get_address(&s(&env, "alice")).unwrap();
    assert!(!rec.verified);

    // Re-verify records a fresh timestamp, never the stale/revoked one.
    // Prove by configuring expiry and checking that expiry is based on 4_000.
    client.config_verification(&admin, &soroban_sdk::Symbol::new(&env, "github"), &100, &0);
    env.ledger().with_mut(|l| l.timestamp = 4_000);
    client.verify(&admin, &s(&env, "alice"));
    let rec = client.get_address(&s(&env, "alice")).unwrap();
    assert!(rec.verified);

    // At 4_099 (within 100s of new verification) a second verify is rejected as already verified.
    env.ledger().with_mut(|l| l.timestamp = 4_099);
    let err = client
        .try_verify(&admin, &s(&env, "alice"))
        .expect_err("still active")
        .expect("contract error");
    assert_eq!(err, ContractError::AlreadyVerified);

    // At 4_100 it is expired (based on new timestamp, not old 2_000) so re-verify is allowed.
    env.ledger().with_mut(|l| l.timestamp = 4_100);
    client.verify(&admin, &s(&env, "alice"));
    let rec = client.get_address(&s(&env, "alice")).unwrap();
    assert!(rec.verified);
}

#[test]
fn expiry_uses_new_verified_at_after_reverify() {
    let env = Env::default();
    let (admin, user, client) = setup(&env);
    env.mock_all_auths();

    client.config_verification(&admin, &soroban_sdk::Symbol::new(&env, "github"), &100, &0);
    client.register(&s(&env, "bob"), &user, &Vec::new(&env));

    env.ledger().with_mut(|l| l.timestamp = 1_000);
    client.verify(&admin, &s(&env, "bob"));

    // Expire the first verification, then re-verify at a later timestamp.
    env.ledger().with_mut(|l| l.timestamp = 1_100);
    // expired now: verify should succeed (renews) rather than AlreadyVerified.
    client.verify(&admin, &s(&env, "bob"));

    // New expiry is based on 1_100 + 100, not 1_000 + 100.
    env.ledger().with_mut(|l| l.timestamp = 1_150);
    let err = client
        .try_verify(&admin, &s(&env, "bob"))
        .expect_err("should still be active at 1_150")
        .expect("contract error");
    assert_eq!(err, ContractError::AlreadyVerified);

    env.ledger().with_mut(|l| l.timestamp = 1_200);
    client.verify(&admin, &s(&env, "bob")); // expired relative to 1_100, so renewal allowed
    assert!(client.get_address(&s(&env, "bob")).unwrap().verified);
}

#[test]
fn revoke_on_unverified_record_fails_without_side_effects() {
    let env = Env::default();
    let (admin, user, client) = setup(&env);
    env.mock_all_auths();
    client.register(&s(&env, "carol"), &user, &Vec::new(&env));

    let err = client
        .try_revoke_verification(&admin, &s(&env, "carol"), &5)
        .expect_err("not verified")
        .expect("contract error");
    assert_eq!(err, ContractError::NotVerified);
    assert!(!client.get_address(&s(&env, "carol")).unwrap().verified);
}

#[test]
fn verify_unknown_user_fails() {
    let env = Env::default();
    let (admin, _user, client) = setup(&env);
    env.mock_all_auths();
    let err = client
        .try_verify(&admin, &s(&env, "ghost"))
        .expect_err("unknown")
        .expect("contract error");
    assert_eq!(err, ContractError::NotRegistered);
}
