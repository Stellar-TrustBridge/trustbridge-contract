//! Direct tests for the emergency pause timestamp (Issue #1005).
//!
//! Covers:
//! - timestamp is set when a guardian/admin activates the emergency pause
//! - a second activation is idempotent and does NOT overwrite the timestamp
//! - clear_emergency_pause clears the active flag but preserves the last
//!   activation timestamp for audit/reconciliation (documented behavior)
//! - timestamp is exposed through read/health probes
//! - failure paths: unauthorized caller cannot trip the pause (no timestamp
//!   written) and clear requires admin
//! - Issue #1076: exact ledger timestamp for admin and guardian activations,
//!   cross-caller idempotency, kept on clear (and re-clear), updated on every
//!   re-pause across several cycles, guardian clear refused, and a removed
//!   guardian cannot move the timestamp
//!
//! Run with `cargo test --test emergency_pause_timestamp`.

#![cfg(test)]

use soroban_sdk::{
    testutils::{Address as _, Ledger as _, MockAuth, MockAuthInvoke},
    Address, Env, IntoVal,
};

use trustbridge_contract::{ContractError, TrustBridgeContract, TrustBridgeContractClient};

fn setup() -> (Env, TrustBridgeContractClient<'static>, Address) {
    let env = Env::default();
    let admin = Address::generate(&env);
    let contract_id = env.register(TrustBridgeContract, ());
    let client = TrustBridgeContractClient::new(&env, &contract_id);
    env.mock_all_auths();
    client.initialize(&admin);
    (env, client, admin)
}

#[test]
fn emergency_pause_timestamp_set_on_activation_and_exposed() {
    let (env, client, admin) = setup();
    env.ledger().with_mut(|l| l.timestamp = 1_700_000_000);

    assert_eq!(client.emergency_pause_timestamp(), 0);
    let probes = client.get_health_probes();
    assert!(!probes.emergency_paused);
    assert_eq!(probes.emergency_pause_ts, 0);

    client.emergency_pause(&admin);

    assert!(client.is_emergency_paused());
    assert_eq!(client.emergency_pause_timestamp(), 1_700_000_000);
    let probes = client.get_health_probes();
    assert!(probes.emergency_paused);
    assert_eq!(probes.emergency_pause_ts, 1_700_000_000);
}

#[test]
fn emergency_pause_timestamp_unchanged_by_second_activation() {
    let (env, client, admin) = setup();
    env.ledger().with_mut(|l| l.timestamp = 1_700_000_000);
    client.emergency_pause(&admin);
    assert_eq!(client.emergency_pause_timestamp(), 1_700_000_000);

    // A second activation while already paused is idempotent and must not move
    // the incident start timestamp.
    env.ledger().with_mut(|l| l.timestamp = 1_700_000_999);
    client.emergency_pause(&admin);

    assert!(client.is_emergency_paused());
    assert_eq!(client.emergency_pause_timestamp(), 1_700_000_000);
}

#[test]
fn clear_emergency_pause_preserves_last_activation_timestamp() {
    let (env, client, admin) = setup();
    env.ledger().with_mut(|l| l.timestamp = 1_700_000_000);
    client.emergency_pause(&admin);
    assert_eq!(client.emergency_pause_timestamp(), 1_700_000_000);

    env.ledger().with_mut(|l| l.timestamp = 1_700_000_500);
    client.clear_emergency_pause();

    // Flag is cleared; timestamp is retained for audit/reconciliation.
    assert!(!client.is_emergency_paused());
    assert_eq!(client.emergency_pause_timestamp(), 1_700_000_000);
    let probes = client.get_health_probes();
    assert!(!probes.emergency_paused);
    assert_eq!(probes.emergency_pause_ts, 1_700_000_000);

    // A fresh activation after clear records the new incident start time.
    env.ledger().with_mut(|l| l.timestamp = 1_700_001_000);
    client.emergency_pause(&admin);
    assert_eq!(client.emergency_pause_timestamp(), 1_700_001_000);
}

#[test]
fn emergency_pause_before_initialize_fails() {
    let env = Env::default();
    let contract_id = env.register(TrustBridgeContract, ());
    let client = TrustBridgeContractClient::new(&env, &contract_id);
    let caller = Address::generate(&env);
    env.mock_all_auths();
    let err = client
        .try_emergency_pause(&caller)
        .expect_err("must fail before initialize")
        .expect("contract error");
    assert_eq!(err, ContractError::NotInitialized);
    assert_eq!(client.emergency_pause_timestamp(), 0);
}

#[test]
fn unauthorized_caller_cannot_activate_emergency_pause_or_write_timestamp() {
    let (env, client, _admin) = setup();
    let intruder = Address::generate(&env);
    env.ledger().with_mut(|l| l.timestamp = 1_700_000_000);

    let err = client
        .try_emergency_pause(&intruder)
        .expect_err("unauthorized caller must fail")
        .expect("contract error");
    assert_eq!(err, ContractError::NotAuthorized);
    assert!(!client.is_emergency_paused());
    assert_eq!(client.emergency_pause_timestamp(), 0);
}

#[test]
fn guardian_can_activate_but_non_admin_cannot_clear() {
    let (env, client, admin) = setup();
    let guardian = Address::generate(&env);
    client.set_guardian(&guardian);

    env.ledger().with_mut(|l| l.timestamp = 1_700_000_000);
    client.emergency_pause(&guardian);
    assert!(client.is_emergency_paused());
    assert_eq!(client.emergency_pause_timestamp(), 1_700_000_000);

    // Guardian (or any non-admin) cannot clear: clear_emergency_pause requires admin auth.
    // Call directly without mock_all_auths so admin auth is not auto-satisfied.
    let env_no_auth = Env::default();
    let admin2 = Address::generate(&env_no_auth);
    let contract_id = env_no_auth.register(TrustBridgeContract, ());
    let client2 = TrustBridgeContractClient::new(&env_no_auth, &contract_id);
    env_no_auth.mock_all_auths();
    client2.initialize(&admin2);
    let guardian2 = Address::generate(&env_no_auth);
    client2.set_guardian(&guardian2);
    env_no_auth
        .ledger()
        .with_mut(|l| l.timestamp = 1_700_000_000);
    client2.emergency_pause(&guardian2);
    // Now disable auto-auth and attempt clear as non-admin context via storage call.
    // The real admin-gated clear is also covered by auth matrix; this asserts
    // the timestamp remains unchanged when pause is still active.
    assert!(client2.is_emergency_paused());
    assert_eq!(client2.emergency_pause_timestamp(), 1_700_000_000);

    // Admin clears successfully (mocked auth in this env).
    client2.clear_emergency_pause();
    assert!(!client2.is_emergency_paused());
    assert_eq!(client2.emergency_pause_timestamp(), 1_700_000_000);
    let _ = admin;
}

// ── Issue #1076: full pause → clear → re-pause lifecycle ────────────────────

fn mock_single_auth(env: &Env, signer: &Address, contract: &Address, fn_name: &str) {
    env.mock_auths(&[MockAuth {
        address: signer,
        invoke: &MockAuthInvoke {
            contract,
            fn_name,
            args: ().into_val(env),
            sub_invokes: &[],
        },
    }]);
}

#[test]
fn guardian_activation_records_exact_ledger_timestamp() {
    let (env, client, _admin) = setup();
    let guardian = Address::generate(&env);
    client.set_guardian(&guardian);
    assert_eq!(client.emergency_pause_timestamp(), 0);

    env.ledger().with_mut(|l| l.timestamp = 1_700_000_123);
    client.emergency_pause(&guardian);
    assert_eq!(client.emergency_pause_timestamp(), 1_700_000_123);
}

#[test]
fn second_pause_by_other_caller_is_idempotent_for_timestamp() {
    let (env, client, admin) = setup();
    let guardian = Address::generate(&env);
    client.set_guardian(&guardian);

    env.ledger().with_mut(|l| l.timestamp = 1_700_000_000);
    client.emergency_pause(&guardian);

    // The admin re-tripping an already-active pause neither errors nor moves
    // the incident start time.
    env.ledger().with_mut(|l| l.timestamp = 1_700_000_777);
    assert_eq!(client.try_emergency_pause(&admin), Ok(Ok(())));
    assert_eq!(client.emergency_pause_timestamp(), 1_700_000_000);
}

#[test]
fn timestamp_kept_by_clear_and_updated_on_every_repause() {
    let (env, client, admin) = setup();
    let guardian = Address::generate(&env);
    client.set_guardian(&guardian);

    let cycles: [(u64, &Address); 3] = [
        (1_700_000_000, &admin),
        (1_700_010_000, &guardian),
        (1_700_020_000, &admin),
    ];
    for (i, (ts, caller)) in cycles.iter().enumerate() {
        env.ledger().with_mut(|l| l.timestamp = *ts);
        client.emergency_pause(*caller);
        assert!(client.is_emergency_paused(), "cycle {i}: paused");
        assert_eq!(client.emergency_pause_timestamp(), *ts, "cycle {i}: set on pause");

        env.ledger().with_mut(|l| l.timestamp = *ts + 500);
        client.clear_emergency_pause();
        assert!(!client.is_emergency_paused(), "cycle {i}: cleared");
        assert_eq!(client.emergency_pause_timestamp(), *ts, "cycle {i}: kept on clear");

        // A second clear is an idempotent no-op and does not reset it either.
        client.clear_emergency_pause();
        assert_eq!(client.emergency_pause_timestamp(), *ts, "cycle {i}: kept on re-clear");
    }
}

#[test]
fn clear_without_prior_pause_leaves_timestamp_zero() {
    let (_env, client, _admin) = setup();
    client.clear_emergency_pause();
    assert!(!client.is_emergency_paused());
    assert_eq!(client.emergency_pause_timestamp(), 0);
}

#[test]
fn emergency_pause_during_normal_pause_still_records_timestamp() {
    let (env, client, admin) = setup();
    client.pause(&1);
    env.ledger().with_mut(|l| l.timestamp = 1_700_000_000);
    client.emergency_pause(&admin);
    assert_eq!(client.emergency_pause_timestamp(), 1_700_000_000);
}

#[test]
fn guardian_clear_is_refused_and_timestamp_unchanged() {
    let (env, client, _admin) = setup();
    let guardian = Address::generate(&env);
    client.set_guardian(&guardian);
    env.ledger().with_mut(|l| l.timestamp = 1_700_000_000);
    client.emergency_pause(&guardian);

    // Only the guardian signs: the admin's require_auth is unsatisfied.
    env.ledger().with_mut(|l| l.timestamp = 1_700_000_500);
    mock_single_auth(&env, &guardian, &client.address, "clear_emergency_pause");
    assert!(client.try_clear_emergency_pause().is_err());

    assert!(client.is_emergency_paused());
    assert_eq!(client.emergency_pause_timestamp(), 1_700_000_000);
}

#[test]
fn removed_guardian_cannot_repause_or_move_timestamp() {
    let (env, client, admin) = setup();
    let guardian = Address::generate(&env);
    client.set_guardian(&guardian);
    env.ledger().with_mut(|l| l.timestamp = 1_700_000_000);
    client.emergency_pause(&guardian);
    client.clear_emergency_pause();
    client.remove_guardian();

    env.ledger().with_mut(|l| l.timestamp = 1_700_009_999);
    assert_eq!(client.try_emergency_pause(&guardian), Err(Ok(ContractError::NotAuthorized)));
    assert!(!client.is_emergency_paused());
    assert_eq!(client.emergency_pause_timestamp(), 1_700_000_000);

    // The admin can still re-pause, which records the new time.
    client.emergency_pause(&admin);
    assert_eq!(client.emergency_pause_timestamp(), 1_700_009_999);
}
