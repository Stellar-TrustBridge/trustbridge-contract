//! Contract-client tests for verification expiry and `get_verification_config`
//! (Issue #1080).
//!
//! Every assertion goes through the generated `TrustBridgeContractClient`, never
//! storage helpers, so the tests pin the public ABI that payout tooling uses:
//!
//! - `get_verification_expiry` is `verified_at + expires_in` from the
//!   configured window, and `None` whenever expiry cannot apply
//! - a verification read one second before expiry is still payable; at the
//!   exact expiry second (and after) it is not
//! - `get_address_if_verified` (the verified-only payout lookup) refuses an
//!   expired verification with `NotVerified`
//! - the configuration is read lazily, so it applies to **all** verifications,
//!   including ones made before `config_verification` was called
//! - `config_verification` is admin-only, one-shot, refused while paused and
//!   before `initialize`, and a rejected call leaves no configuration behind
//!
//! The rules are documented in `docs/REGISTRY_INVARIANTS.md`
//! ("Verification expiry window") and `docs/ABI.md`.

#![cfg(test)]

use soroban_sdk::{
    testutils::Address as _, testutils::Ledger as _, Address, Env, String, Symbol, Vec,
};
use trustbridge_contract::{
    ContractError, TrustBridgeContract, TrustBridgeContractClient, VerificationConfig,
};

const WINDOW: u64 = 100;

fn s(env: &Env, v: &str) -> String {
    String::from_str(env, v)
}

fn at(env: &Env, timestamp: u64) {
    env.ledger().with_mut(|l| l.timestamp = timestamp);
}

fn setup(env: &Env) -> (Address, TrustBridgeContractClient<'_>) {
    let admin = Address::generate(env);
    let contract_id = env.register(TrustBridgeContract, ());
    let client = TrustBridgeContractClient::new(env, &contract_id);
    env.mock_all_auths();
    client.initialize(&admin);
    (admin, client)
}

fn configure(env: &Env, client: &TrustBridgeContractClient<'_>, admin: &Address, expires_in: u64) {
    client.config_verification(admin, &Symbol::new(env, "github"), &expires_in, &2);
}

/// Registers `name` to a fresh address and verifies it at ledger time `when`.
fn register_and_verify(
    env: &Env,
    client: &TrustBridgeContractClient<'_>,
    admin: &Address,
    name: &str,
    when: u64,
) {
    let user = Address::generate(env);
    client.register(&s(env, name), &user, &Vec::new(env));
    at(env, when);
    client.verify(admin, &s(env, name));
}

fn expiry(client: &TrustBridgeContractClient<'_>, env: &Env, name: &str) -> Option<u64> {
    client.get_verification_expiry(&s(env, name))
}

fn active(client: &TrustBridgeContractClient<'_>, env: &Env, name: &str) -> bool {
    client.is_verification_active(&s(env, name))
}

/// `true` when the verified-only payout lookup resolves an address.
fn payable(client: &TrustBridgeContractClient<'_>, env: &Env, name: &str) -> bool {
    client.try_get_address_if_verified(&s(env, name)).is_ok()
}

/// The error the verified-only payout lookup refuses `name` with.
fn refusal(client: &TrustBridgeContractClient<'_>, env: &Env, name: &str) -> ContractError {
    client
        .try_get_address_if_verified(&s(env, name))
        .expect_err("payout lookup must be refused")
        .expect("contract error")
}

// ── get_verification_config ────────────────────────────────────────────────

#[test]
fn config_is_none_until_configured_and_round_trips_through_client() {
    let env = Env::default();
    let (admin, client) = setup(&env);

    assert_eq!(client.get_verification_config(), None);

    configure(&env, &client, &admin, WINDOW);

    assert_eq!(
        client.get_verification_config(),
        Some(VerificationConfig {
            attestation: Symbol::new(&env, "github"),
            expires_in: WINDOW,
            threshold: 2,
        })
    );
}

#[test]
fn second_config_call_is_rejected_and_original_window_still_applies() {
    let env = Env::default();
    let (admin, client) = setup(&env);
    configure(&env, &client, &admin, WINDOW);
    register_and_verify(&env, &client, &admin, "alice", 1_000);

    let err = client
        .try_config_verification(&admin, &Symbol::new(&env, "other"), &5_000, &9)
        .expect_err("config_verification is one-shot")
        .expect("contract error");
    assert_eq!(err, ContractError::AlreadyInitialized);

    let config = client.get_verification_config().expect("config kept");
    assert_eq!(config.attestation, Symbol::new(&env, "github"));
    assert_eq!(config.expires_in, WINDOW);
    assert_eq!(config.threshold, 2);
    assert_eq!(expiry(&client, &env, "alice"), Some(1_000 + WINDOW));
}

#[test]
fn non_admin_cannot_configure_verification() {
    let env = Env::default();
    let (admin, client) = setup(&env);
    register_and_verify(&env, &client, &admin, "alice", 1_000);
    let stranger = Address::generate(&env);

    let err = client
        .try_config_verification(&stranger, &Symbol::new(&env, "github"), &1, &0)
        .expect_err("only the admin may configure verification")
        .expect("contract error");
    assert_eq!(err, ContractError::NotAuthorized);

    // No partial privileged state: no config, and nothing can expire.
    assert_eq!(client.get_verification_config(), None);
    assert_eq!(expiry(&client, &env, "alice"), None);
    at(&env, 1_000_000);
    assert!(active(&client, &env, "alice"));

    // The admin can still configure afterwards.
    configure(&env, &client, &admin, WINDOW);
    let config = client.get_verification_config();
    assert_eq!(config.map(|c| c.expires_in), Some(WINDOW));
}

#[test]
fn config_verification_is_refused_while_paused() {
    let env = Env::default();
    let (admin, client) = setup(&env);
    client.pause(&1);

    let err = client
        .try_config_verification(&admin, &Symbol::new(&env, "github"), &WINDOW, &2)
        .expect_err("paused contract refuses config changes")
        .expect("contract error");
    assert_eq!(err, ContractError::Paused);
    assert_eq!(client.get_verification_config(), None);
}

#[test]
fn config_verification_requires_initialize() {
    let env = Env::default();
    env.mock_all_auths();
    let contract_id = env.register(TrustBridgeContract, ());
    let client = TrustBridgeContractClient::new(&env, &contract_id);
    let caller = Address::generate(&env);

    let err = client
        .try_config_verification(&caller, &Symbol::new(&env, "github"), &WINDOW, &2)
        .expect_err("uninitialized contract refuses config")
        .expect("contract error");
    assert_eq!(err, ContractError::NotInitialized);
    assert_eq!(client.get_verification_config(), None);
}

// ── get_verification_expiry ────────────────────────────────────────────────

#[test]
fn expiry_is_verified_at_plus_configured_window() {
    let env = Env::default();
    let (admin, client) = setup(&env);
    configure(&env, &client, &admin, WINDOW);

    at(&env, 500);
    register_and_verify(&env, &client, &admin, "alice", 1_000);
    register_and_verify(&env, &client, &admin, "bob", 2_500);

    // Computed from each record's own verification time, not registration
    // time and not the current ledger time.
    assert_eq!(expiry(&client, &env, "alice"), Some(1_000 + WINDOW));
    assert_eq!(expiry(&client, &env, "bob"), Some(2_500 + WINDOW));
}

#[test]
fn expiry_is_none_when_it_cannot_apply() {
    let env = Env::default();
    let (admin, client) = setup(&env);

    // Verified, but verification never configured.
    register_and_verify(&env, &client, &admin, "alice", 1_000);
    assert_eq!(expiry(&client, &env, "alice"), None);

    configure(&env, &client, &admin, WINDOW);

    // Registered but never verified.
    client.register(&s(&env, "bob"), &Address::generate(&env), &Vec::new(&env));
    assert_eq!(expiry(&client, &env, "bob"), None);

    // Never registered.
    assert_eq!(expiry(&client, &env, "ghost"), None);

    // Revoked.
    client.revoke_verification(&admin, &s(&env, "alice"), &5);
    assert_eq!(expiry(&client, &env, "alice"), None);
}

#[test]
fn zero_window_never_expires() {
    let env = Env::default();
    let (admin, client) = setup(&env);
    configure(&env, &client, &admin, 0);
    register_and_verify(&env, &client, &admin, "alice", 1_000);

    assert_eq!(expiry(&client, &env, "alice"), None);
    at(&env, 10_000_000);
    assert!(active(&client, &env, "alice"));
    assert!(payable(&client, &env, "alice"));
}

// ── expiry boundary and the payout lookup ──────────────────────────────────

#[test]
fn verification_just_before_expiry_is_still_payable() {
    let env = Env::default();
    let (admin, client) = setup(&env);
    configure(&env, &client, &admin, WINDOW);
    register_and_verify(&env, &client, &admin, "alice", 1_000);

    at(&env, 1_000 + WINDOW - 1);
    assert!(active(&client, &env, "alice"));
    let record = client.get_address_if_verified(&s(&env, "alice"));
    assert!(record.verified);
}

#[test]
fn verification_at_and_after_expiry_is_refused_by_payout_lookup() {
    let env = Env::default();
    let (admin, client) = setup(&env);
    configure(&env, &client, &admin, WINDOW);
    register_and_verify(&env, &client, &admin, "alice", 1_000);

    // `now >= verified_at + expires_in` is expired: the exact second counts.
    for now in [1_000 + WINDOW, 1_000 + WINDOW + 1, 1_000 + 10 * WINDOW] {
        at(&env, now);
        assert!(!active(&client, &env, "alice"), "active at {now}");
        assert_eq!(
            refusal(&client, &env, "alice"),
            ContractError::NotVerified,
            "payable at {now}"
        );
        // get_verification_expiry reports the deadline; it does not check
        // whether it has passed.
        assert_eq!(expiry(&client, &env, "alice"), Some(1_000 + WINDOW));
    }

    // Expiry is lazy: the raw flag in `get_address` is not cleared, which is
    // exactly why payout tooling must not read it.
    assert!(client.get_address(&s(&env, "alice")).unwrap().verified);
    // An unregistered username is still distinguished from an expired one.
    assert_eq!(
        refusal(&client, &env, "ghost"),
        ContractError::NotRegistered
    );
}

#[test]
fn reverify_after_expiry_restores_payout_with_a_new_deadline() {
    let env = Env::default();
    let (admin, client) = setup(&env);
    configure(&env, &client, &admin, WINDOW);
    register_and_verify(&env, &client, &admin, "alice", 1_000);

    at(&env, 1_000 + WINDOW);
    assert_eq!(refusal(&client, &env, "alice"), ContractError::NotVerified);

    at(&env, 5_000);
    client.verify(&admin, &s(&env, "alice"));
    assert_eq!(expiry(&client, &env, "alice"), Some(5_000 + WINDOW));
    assert!(payable(&client, &env, "alice"));

    at(&env, 5_000 + WINDOW);
    assert_eq!(refusal(&client, &env, "alice"), ContractError::NotVerified);
}

// ── config applies to existing verifications ───────────────────────────────

#[test]
fn config_applies_to_verifications_made_before_it_was_set() {
    let env = Env::default();
    let (admin, client) = setup(&env);

    // Verified while no window exists: payable indefinitely.
    register_and_verify(&env, &client, &admin, "early", 1_000);
    at(&env, 5_000);
    assert!(payable(&client, &env, "early"));

    // Configuring the window afterwards applies to that existing verification
    // too (the config is read at query time, not copied at verify time), so a
    // stale verification stops paying out immediately.
    configure(&env, &client, &admin, WINDOW);
    assert_eq!(expiry(&client, &env, "early"), Some(1_000 + WINDOW));
    assert!(!active(&client, &env, "early"));
    assert_eq!(refusal(&client, &env, "early"), ContractError::NotVerified);

    // A verification made after configuration uses the same window.
    register_and_verify(&env, &client, &admin, "late", 5_010);
    assert_eq!(expiry(&client, &env, "late"), Some(5_010 + WINDOW));
    assert!(payable(&client, &env, "late"));
}
