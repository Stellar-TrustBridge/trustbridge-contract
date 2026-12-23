//! Contract-client coverage for `get_network_tag` and `adopt_network_tag`
//! (Issue #231 behaviour, pinned by Issue #1073).
//!
//! Every assertion goes through the generated `TrustBridgeContractClient`.
//! The only raw storage access is in [`make_legacy`], which deletes the
//! recorded tag to reproduce an instance initialized before network tagging
//! existed — there is no entry point that can produce that state.
//!
//! Documented semantics under test (see `src/lib.rs` and
//! `docs/DEPLOYMENT.md#network-tag-issue-231`):
//!
//! - `initialize` records `env.ledger().network_id()`; `get_network_tag`
//!   returns it.
//! - A legacy (untagged) instance returns `None`.
//! - `adopt_network_tag` is admin-only and tags an untagged instance once.
//!   A second adopt on the **same** network is a no-op `Ok(())`; an adopt on a
//!   **different** network is rejected with `NetworkMismatch` and never
//!   re-stamps the tag.
//! - `get_network_tag` is a plain read: it is not network-gated, so after the
//!   ledger moves to another network it still returns the recorded tag, while
//!   every mutating entry point returns `NetworkMismatch`.
//!
//! Run with `cargo test --test network_tag`.

#![cfg(test)]

use soroban_sdk::{
    symbol_short,
    testutils::{Address as _, Ledger as _, MockAuth, MockAuthInvoke},
    Address, BytesN, Env, IntoVal,
};
use trustbridge_contract::{ContractError, TrustBridgeContract, TrustBridgeContractClient};

/// A network id that cannot collide with the default test network.
const OTHER_NETWORK: [u8; 32] = [0xAB; 32];

fn setup() -> (Env, TrustBridgeContractClient<'static>, Address) {
    let env = Env::default();
    env.mock_all_auths();
    let contract_id = env.register(TrustBridgeContract, ());
    let client = TrustBridgeContractClient::new(&env, &contract_id);
    let admin = Address::generate(&env);
    client.initialize(&admin);
    (env, client, admin)
}

/// Removes the recorded tag, reproducing an instance initialized before
/// network tagging existed. This is test arrangement only; every assertion
/// afterwards goes through the client.
fn make_legacy(env: &Env, client: &TrustBridgeContractClient) {
    env.as_contract(&client.address, || {
        env.storage().instance().remove(&symbol_short!("network"));
    });
}

/// Moves the ledger onto a different network, so the same contract state now
/// executes somewhere other than where it was tagged.
fn switch_network(env: &Env) -> BytesN<32> {
    assert_ne!(
        env.ledger().network_id(),
        BytesN::from_array(env, &OTHER_NETWORK),
        "test network must differ from OTHER_NETWORK"
    );
    env.ledger().with_mut(|li| li.network_id = OTHER_NETWORK);
    env.ledger().network_id()
}

// ── get_network_tag ──────────────────────────────────────────────────────────

/// Happy path: `initialize` records the live network id.
#[test]
fn tag_equals_ledger_network_id_after_initialize() {
    let (env, client, _admin) = setup();
    assert_eq!(client.get_network_tag(), Some(env.ledger().network_id()));
}

/// An uninitialized instance has no tag and the read does not error.
#[test]
fn tag_is_none_before_initialize() {
    let env = Env::default();
    let client = TrustBridgeContractClient::new(&env, &env.register(TrustBridgeContract, ()));
    assert_eq!(client.get_network_tag(), None);
}

/// A legacy instance initialized before tagging existed reports `None`.
#[test]
fn legacy_instance_without_tag_returns_none() {
    let (env, client, _admin) = setup();
    make_legacy(&env, &client);
    assert_eq!(client.get_network_tag(), None);
}

// ── adopt_network_tag: happy path and idempotency ───────────────────────────

/// Admin adopts the live network on a legacy instance; the tag is set exactly
/// once and a second adopt on the same network is a documented no-op.
#[test]
fn adopt_sets_tag_once_and_same_network_readopt_is_noop() {
    let (env, client, _admin) = setup();
    make_legacy(&env, &client);
    assert_eq!(client.get_network_tag(), None);

    client.adopt_network_tag();
    let live = env.ledger().network_id();
    assert_eq!(client.get_network_tag(), Some(live.clone()));

    // Same network: Ok(()) and the tag is unchanged (safe for migration scripts).
    assert_eq!(client.try_adopt_network_tag(), Ok(Ok(())));
    assert_eq!(client.get_network_tag(), Some(live));
}

/// Adopting on an already-tagged instance (fresh `initialize`) on the same
/// network is also a no-op.
#[test]
fn adopt_on_initialized_same_network_is_noop() {
    let (env, client, _admin) = setup();
    assert_eq!(client.try_adopt_network_tag(), Ok(Ok(())));
    assert_eq!(client.get_network_tag(), Some(env.ledger().network_id()));
}

/// A legacy instance restored onto another network is still untagged, so it
/// is allowed through and adopting stamps the network it is running on.
#[test]
fn legacy_instance_adopts_whatever_network_it_runs_on() {
    let (env, client, _admin) = setup();
    make_legacy(&env, &client);
    let other = switch_network(&env);

    client.adopt_network_tag();
    assert_eq!(client.get_network_tag(), Some(other));
}

// ── adopt_network_tag: failure paths ────────────────────────────────────────

/// Failure path 1 — second adopt on a different network is rejected with
/// `NetworkMismatch` and the original tag is never re-stamped.
#[test]
fn second_adopt_on_different_network_is_rejected() {
    let (env, client, _admin) = setup();
    make_legacy(&env, &client);
    client.adopt_network_tag();
    let original = env.ledger().network_id();

    switch_network(&env);
    assert_eq!(client.try_adopt_network_tag(), Err(Ok(ContractError::NetworkMismatch)));
    assert_eq!(client.get_network_tag(), Some(original));
}

/// Failure path 2 — a non-admin signer is refused; the legacy instance stays
/// untagged.
#[test]
fn non_admin_cannot_adopt() {
    let (env, client, _admin) = setup();
    make_legacy(&env, &client);

    let intruder = Address::generate(&env);
    env.mock_auths(&[MockAuth {
        address: &intruder,
        invoke: &MockAuthInvoke {
            contract: &client.address,
            fn_name: "adopt_network_tag",
            args: ().into_val(&env),
            sub_invokes: &[],
        },
    }]);
    assert!(
        client.try_adopt_network_tag().is_err(),
        "adopt_network_tag must require the admin's auth"
    );
    assert_eq!(client.get_network_tag(), None);
}

/// Failure path 3 — adopting while paused returns `Paused` and writes nothing.
#[test]
fn adopt_while_paused_is_rejected() {
    let (env, client, _admin) = setup();
    make_legacy(&env, &client);
    client.pause(&1);

    assert_eq!(client.try_adopt_network_tag(), Err(Ok(ContractError::Paused)));
    assert_eq!(client.get_network_tag(), None);
}

/// Failure path 4 — adopting before `initialize` returns `NotInitialized`.
#[test]
fn adopt_before_initialize_is_rejected() {
    let env = Env::default();
    env.mock_all_auths();
    let client = TrustBridgeContractClient::new(&env, &env.register(TrustBridgeContract, ()));

    assert_eq!(client.try_adopt_network_tag(), Err(Ok(ContractError::NotInitialized)));
    assert_eq!(client.get_network_tag(), None);
}

// ── Reads and writes after the network changes ──────────────────────────────

/// After adoption, moving to another network leaves `get_network_tag`
/// readable (it is not network-gated) while mutating entry points return
/// `NetworkMismatch` — the documented split between reads and writes.
#[test]
fn reads_after_adoption_on_other_network_return_tag_writes_mismatch() {
    let (env, client, _admin) = setup();
    make_legacy(&env, &client);
    client.adopt_network_tag();
    let original = env.ledger().network_id();

    switch_network(&env);

    // Read: still answers with the recorded (now foreign) tag, so a consumer
    // can compare it against the network it believes it is on.
    assert_eq!(client.get_network_tag(), Some(original.clone()));
    assert_ne!(client.get_network_tag(), Some(env.ledger().network_id()));

    // Writes: fail closed.
    assert_eq!(client.try_set_cooldown(&42), Err(Ok(ContractError::NetworkMismatch)));
    assert_eq!(client.try_pause(&1), Err(Ok(ContractError::NetworkMismatch)));
    assert!(!client.is_paused());
    assert_eq!(client.get_network_tag(), Some(original));
}
