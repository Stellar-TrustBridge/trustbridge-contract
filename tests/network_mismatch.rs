//! Tests for `require_matching_network` on all mutating entrypoints (Issue #231).
//!
//! `require_initialized` — called by every gated entrypoint — invokes
//! `require_matching_network`, which compares the network id stored at
//! `initialize` time against the network the contract is currently executing
//! on. If they differ it returns `ContractError::NetworkMismatch` (code 30).
//!
//! The Soroban test host derives `network_id` from the network passphrase set
//! on `Env::ledger()`. The default test environment uses the passphrase
//! `"Test SDF Network ; September 2015"`, so recording a *different* passphrase
//! at init time simulates state that was snapshotted on one network and
//! restored onto another.
//!
//! # Strategy
//!
//! We cannot directly change `NETWORK_KEY` in storage from outside a contract
//! invocation. Instead we:
//!
//! 1. Create an `Env` that already has a specific network passphrase.
//! 2. Initialize the contract on that env (stores its network_id).
//! 3. Mutate the ledger `network_id` in place to a **different** value, so the
//!    same contract state now executes on another network.
//! 4. Execute every mutating entrypoint and assert each one returns
//!    `NetworkMismatch`.
//!
//! Two `Env` instances do **not** share storage in the Soroban test host, and
//! `Env::register_at` is not a public testutils API — so the network boundary
//! is crossed by rewriting `LedgerInfo::network_id` on the single `Env` rather
//! than by registering the contract a second time on a second `Env`.
//!
//! # Validate command
//!
//! ```text
//! cargo test network
//! ```

#![cfg(test)]

use soroban_sdk::{
    testutils::{Address as _, Ledger as _, LedgerInfo},
    Address, Env, Vec,
};
use trustbridge_contract::{ContractError, Role, TrustBridgeContract};

// ─── helpers ─────────────────────────────────────────────────────────────────

fn s(env: &Env, text: &str) -> soroban_sdk::String {
    soroban_sdk::String::from_str(env, text)
}

/// Creates an Env with a custom network passphrase so `network_id` (SHA-256
/// of the passphrase) differs from the default test network.
fn env_with_passphrase(passphrase: &str) -> Env {
    let env = Env::default();
    env.ledger().set(LedgerInfo {
        timestamp: 1_000_000,
        protocol_version: env.ledger().get().protocol_version,
        sequence_number: 100,
        network_id: sha256_passphrase(passphrase),
        base_reserve: 5_000_000,
        min_temp_entry_ttl: 16,
        min_persistent_entry_ttl: 4096,
        max_entry_ttl: 6_312_000,
    });
    env
}

/// Minimal deterministic SHA-256 stand-in using the SDK's own hash facility.
/// We just need two *different* `BytesN<32>` values — the exact bytes do not
/// matter, only that they differ.
fn sha256_passphrase(passphrase: &str) -> [u8; 32] {
    // Produce a distinguishable 32-byte value from the passphrase by hashing
    // the UTF-8 bytes. In the test host `network_id()` is set via `LedgerInfo`,
    // so we only need two distinct arrays.
    let mut out = [0u8; 32];
    let bytes = passphrase.as_bytes();
    for (i, &b) in bytes.iter().enumerate().take(32) {
        out[i % 32] ^= b.wrapping_add(i as u8);
    }
    // Mix pass index into upper half so short passphrases still differ.
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = byte.wrapping_add((i as u8).wrapping_mul(7));
    }
    out
}

/// Sets up a contract initialized on one network and returns the same `Env`
/// with its ledger `network_id` switched to a *different* network, so every
/// subsequent call executes against state tagged for another network.
///
/// The Soroban test host does not share storage between two `Env` instances,
/// and `Env::register_at` is not a public testutils API — so the cross-network
/// boundary is simulated by mutating the ledger `network_id` in place, the
/// same way `tests/contract_error_codes.rs` and `tests/abi_entrypoints_golden.rs`
/// do. `env_a` and `env_b` are the same `Env` value (cloned), kept as two
/// bindings so the existing call sites read unchanged.
///
/// Returns `(env_a, env_b, admin, user, contract_id)`.
fn setup_cross_network() -> (Env, Env, Address, Address, Address) {
    let env_a = env_with_passphrase("Network-A");

    let admin = Address::generate(&env_a);
    let user = Address::generate(&env_a);

    // Register the contract on env_a and initialize it there.
    let contract_id = env_a.register(TrustBridgeContract, ());
    env_a.mock_all_auths();
    env_a.as_contract(&contract_id, || {
        TrustBridgeContract::initialize(env_a.clone(), admin.clone()).unwrap();
    });

    // Move the same ledger state onto a different network: the recorded
    // network tag now differs from `env.ledger().network_id()`.
    let env_b = env_a.clone();
    env_b
        .ledger()
        .with_mut(|li| li.network_id = sha256_passphrase("Network-B"));

    (env_a, env_b, admin, user, contract_id)
}

// ─── Positive control ────────────────────────────────────────────────────────

/// The same network always succeeds — this is the positive control that proves
/// the setup is correct and the function works at all.
#[test]
fn test_network_same_passphrase_succeeds() {
    let (env_a, _env_b, _admin, user, contract_id) = setup_cross_network();

    // A normal operation on env_a (same network as init) must work.
    env_a.mock_all_auths();
    env_a.as_contract(&contract_id, || {
        TrustBridgeContract::register(
            env_a.clone(),
            s(&env_a, "octocat"),
            user.clone(),
            Vec::new(&env_a),
        )
        .unwrap();
    });
}

// ─── NetworkMismatch on mutating entrypoints ─────────────────────────────────

/// `register` on a mismatched network must return `NetworkMismatch`.
#[test]
fn test_network_mismatch_register() {
    let (_env_a, env_b, _admin, user, contract_id) = setup_cross_network();

    env_b.mock_all_auths();
    let result = env_b.as_contract(&contract_id, || {
        TrustBridgeContract::register(
            env_b.clone(),
            s(&env_b, "octocat"),
            user.clone(),
            Vec::new(&env_b),
        )
    });
    assert_eq!(
        result,
        Err(ContractError::NetworkMismatch),
        "register must fail with NetworkMismatch on wrong network"
    );
}

/// `remove` on a mismatched network must return `NetworkMismatch`.
#[test]
fn test_network_mismatch_remove() {
    let (env_a, env_b, _admin, user, contract_id) = setup_cross_network();

    // Register on the correct network first.
    env_a.mock_all_auths();
    env_a.as_contract(&contract_id, || {
        TrustBridgeContract::register(
            env_a.clone(),
            s(&env_a, "octocat"),
            user.clone(),
            Vec::new(&env_a),
        )
        .unwrap();
    });

    env_b.mock_all_auths();
    let result = env_b.as_contract(&contract_id, || {
        TrustBridgeContract::remove(env_b.clone(), user.clone(), s(&env_b, "octocat"))
    });
    assert_eq!(
        result,
        Err(ContractError::NetworkMismatch),
        "remove must fail with NetworkMismatch on wrong network"
    );
}

/// `verify` on a mismatched network must return `NetworkMismatch`.
#[test]
fn test_network_mismatch_verify() {
    let (env_a, env_b, admin, user, contract_id) = setup_cross_network();

    env_a.mock_all_auths();
    env_a.as_contract(&contract_id, || {
        TrustBridgeContract::register(
            env_a.clone(),
            s(&env_a, "octocat"),
            user.clone(),
            Vec::new(&env_a),
        )
        .unwrap();
    });

    env_b.mock_all_auths();
    let result = env_b.as_contract(&contract_id, || {
        TrustBridgeContract::verify(env_b.clone(), admin.clone(), s(&env_b, "octocat"))
    });
    assert_eq!(
        result,
        Err(ContractError::NetworkMismatch),
        "verify must fail with NetworkMismatch on wrong network"
    );
}

/// `revoke_verification` on a mismatched network must return `NetworkMismatch`.
#[test]
fn test_network_mismatch_revoke_verification() {
    let (env_a, env_b, admin, user, contract_id) = setup_cross_network();

    env_a.mock_all_auths();
    env_a.as_contract(&contract_id, || {
        TrustBridgeContract::register(
            env_a.clone(),
            s(&env_a, "octocat"),
            user.clone(),
            Vec::new(&env_a),
        )
        .unwrap();
        TrustBridgeContract::verify(env_a.clone(), admin.clone(), s(&env_a, "octocat")).unwrap();
    });

    env_b.mock_all_auths();
    let result = env_b.as_contract(&contract_id, || {
        TrustBridgeContract::revoke_verification(
            env_b.clone(),
            admin.clone(),
            s(&env_b, "octocat"),
            1,
        )
    });
    assert_eq!(
        result,
        Err(ContractError::NetworkMismatch),
        "revoke_verification must fail with NetworkMismatch on wrong network"
    );
}

/// `pause` on a mismatched network must return `NetworkMismatch`.
#[test]
fn test_network_mismatch_pause() {
    let (_env_a, env_b, _admin, _user, contract_id) = setup_cross_network();

    env_b.mock_all_auths();
    let result = env_b.as_contract(&contract_id, || {
        TrustBridgeContract::pause(env_b.clone(), 1)
    });
    assert_eq!(
        result,
        Err(ContractError::NetworkMismatch),
        "pause must fail with NetworkMismatch on wrong network"
    );
}

/// `unpause` on a mismatched network must return `NetworkMismatch`.
#[test]
fn test_network_mismatch_unpause() {
    let (_env_a, env_b, _admin, _user, contract_id) = setup_cross_network();

    env_b.mock_all_auths();
    let result = env_b.as_contract(&contract_id, || {
        TrustBridgeContract::unpause(env_b.clone(), 4)
    });
    assert_eq!(
        result,
        Err(ContractError::NetworkMismatch),
        "unpause must fail with NetworkMismatch on wrong network"
    );
}

/// `set_paused(true, ..)` on a mismatched network must return `NetworkMismatch`.
#[test]
fn test_network_mismatch_set_paused() {
    let (_env_a, env_b, _admin, _user, contract_id) = setup_cross_network();

    env_b.mock_all_auths();
    let result = env_b.as_contract(&contract_id, || {
        TrustBridgeContract::set_paused(env_b.clone(), true, 1)
    });
    assert_eq!(
        result,
        Err(ContractError::NetworkMismatch),
        "set_paused must fail with NetworkMismatch on wrong network"
    );
}

/// `set_paused(false, ..)` on a mismatched network must return `NetworkMismatch`.
#[test]
fn test_network_mismatch_set_paused_unpause_path() {
    let (_env_a, env_b, _admin, _user, contract_id) = setup_cross_network();

    env_b.mock_all_auths();
    let result = env_b.as_contract(&contract_id, || {
        TrustBridgeContract::set_paused(env_b.clone(), false, 4)
    });
    assert_eq!(
        result,
        Err(ContractError::NetworkMismatch),
        "set_paused(false) must fail with NetworkMismatch on wrong network"
    );
}

/// `set_role` on a mismatched network must return `NetworkMismatch`.
#[test]
fn test_network_mismatch_set_role() {
    let (_env_a, env_b, _admin, user, contract_id) = setup_cross_network();

    env_b.mock_all_auths();
    let result = env_b.as_contract(&contract_id, || {
        TrustBridgeContract::set_role(env_b.clone(), user.clone(), Role::Verifier)
    });
    assert_eq!(
        result,
        Err(ContractError::NetworkMismatch),
        "set_role must fail with NetworkMismatch on wrong network"
    );
}

/// `remove_role` on a mismatched network must return `NetworkMismatch`.
#[test]
fn test_network_mismatch_remove_role() {
    let (env_a, env_b, _admin, user, contract_id) = setup_cross_network();

    // Grant a role on the correct network first.
    env_a.mock_all_auths();
    env_a.as_contract(&contract_id, || {
        TrustBridgeContract::set_role(env_a.clone(), user.clone(), Role::Verifier).unwrap();
    });

    env_b.mock_all_auths();
    let result = env_b.as_contract(&contract_id, || {
        TrustBridgeContract::remove_role(env_b.clone(), user.clone())
    });
    assert_eq!(
        result,
        Err(ContractError::NetworkMismatch),
        "remove_role must fail with NetworkMismatch on wrong network"
    );
}

/// `set_cooldown` on a mismatched network must return `NetworkMismatch`.
#[test]
fn test_network_mismatch_set_cooldown() {
    let (_env_a, env_b, _admin, _user, contract_id) = setup_cross_network();

    env_b.mock_all_auths();
    let result = env_b.as_contract(&contract_id, || {
        TrustBridgeContract::set_cooldown(env_b.clone(), 3600)
    });
    assert_eq!(
        result,
        Err(ContractError::NetworkMismatch),
        "set_cooldown must fail with NetworkMismatch on wrong network"
    );
}

/// `migrate` on a mismatched network must return `NetworkMismatch`.
#[test]
fn test_network_mismatch_migrate() {
    let (_env_a, env_b, _admin, _user, contract_id) = setup_cross_network();

    env_b.mock_all_auths();
    let result = env_b.as_contract(&contract_id, || {
        TrustBridgeContract::migrate(env_b.clone(), (2, 0, 0))
    });
    assert_eq!(
        result,
        Err(ContractError::NetworkMismatch),
        "migrate must fail with NetworkMismatch on wrong network"
    );
}

/// `set_guardian` on a mismatched network must return `NetworkMismatch`.
#[test]
fn test_network_mismatch_set_guardian() {
    let (_env_a, env_b, _admin, user, contract_id) = setup_cross_network();

    env_b.mock_all_auths();
    let result = env_b.as_contract(&contract_id, || {
        TrustBridgeContract::set_guardian(env_b.clone(), user.clone())
    });
    assert_eq!(
        result,
        Err(ContractError::NetworkMismatch),
        "set_guardian must fail with NetworkMismatch on wrong network"
    );
}

/// `emergency_pause` on a mismatched network must return `NetworkMismatch`.
#[test]
fn test_network_mismatch_emergency_pause() {
    let (_env_a, env_b, admin, _user, contract_id) = setup_cross_network();

    env_b.mock_all_auths();
    let result = env_b.as_contract(&contract_id, || {
        TrustBridgeContract::emergency_pause(env_b.clone(), admin.clone())
    });
    assert_eq!(
        result,
        Err(ContractError::NetworkMismatch),
        "emergency_pause must fail with NetworkMismatch on wrong network"
    );
}

/// `clear_emergency_pause` on a mismatched network must return `NetworkMismatch`.
#[test]
fn test_network_mismatch_clear_emergency_pause() {
    let (_env_a, env_b, _admin, _user, contract_id) = setup_cross_network();

    env_b.mock_all_auths();
    let result = env_b.as_contract(&contract_id, || {
        TrustBridgeContract::clear_emergency_pause(env_b.clone())
    });
    assert_eq!(
        result,
        Err(ContractError::NetworkMismatch),
        "clear_emergency_pause must fail with NetworkMismatch on wrong network"
    );
}

/// `get_all_registered` (which calls `require_initialized`) on a mismatched
/// network must return `NetworkMismatch`.
#[test]
fn test_network_mismatch_get_all_registered() {
    let (_env_a, env_b, _admin, _user, contract_id) = setup_cross_network();

    env_b.mock_all_auths();
    let result = env_b.as_contract(&contract_id, || {
        TrustBridgeContract::get_all_registered(env_b.clone())
    });
    assert_eq!(
        result,
        Err(ContractError::NetworkMismatch),
        "get_all_registered must fail with NetworkMismatch on wrong network"
    );
}

// ─── Error code stability ─────────────────────────────────────────────────────

/// The `NetworkMismatch` error code must be 30 — that code is frozen in the
/// ABI golden and cannot change without a major ABI version bump.
#[test]
fn test_network_mismatch_error_code_is_stable() {
    assert_eq!(
        ContractError::NetworkMismatch.code(),
        30,
        "NetworkMismatch must remain at code 30 (frozen ABI)"
    );
}

// ─── Cross-network deployment misuse (Issue #666) ────────────────────────────

const PUBNET: &str = "Public Global Stellar Network ; September 2015";
const TESTNET: &str = "Test SDF Network ; September 2015";

/// Initializes the contract on `init_net`, then moves the same ledger state to
/// `call_net` — the shape of a snapshot restored onto another network.
fn setup_between(init_net: &str, call_net: &str) -> (Env, Address) {
    let env = env_with_passphrase(init_net);
    let admin = Address::generate(&env);
    let contract_id = env.register(TrustBridgeContract, ());
    env.as_contract(&contract_id, || {
        TrustBridgeContract::initialize(env.clone(), admin.clone()).unwrap();
    });
    env.ledger()
        .with_mut(|li| li.network_id = sha256_passphrase(call_net));
    (env, contract_id)
}

fn register_on(env: &Env, contract_id: &Address) -> Result<(), ContractError> {
    env.mock_all_auths();
    let user = Address::generate(env);
    env.as_contract(contract_id, || {
        TrustBridgeContract::register(env.clone(), s(env, "octocat"), user, Vec::new(env))
    })
}

#[test]
fn test_network_mismatch_pubnet_state_on_testnet_fails_closed() {
    let (env, contract_id) = setup_between(PUBNET, TESTNET);
    assert_eq!(
        register_on(&env, &contract_id),
        Err(ContractError::NetworkMismatch)
    );
    // No partial state: the rejected call must not have written a record.
    // Switch back to the original network to read it.
    env.ledger()
        .with_mut(|li| li.network_id = sha256_passphrase(PUBNET));
    env.as_contract(&contract_id, || {
        assert!(!TrustBridgeContract::has_record(
            env.clone(),
            s(&env, "octocat")
        ));
    });
}

#[test]
fn test_network_mismatch_testnet_state_on_pubnet_fails_closed() {
    let (env, contract_id) = setup_between(TESTNET, PUBNET);
    assert_eq!(
        register_on(&env, &contract_id),
        Err(ContractError::NetworkMismatch)
    );
}

#[test]
fn test_network_matching_pubnet_and_testnet_succeed() {
    for net in [PUBNET, TESTNET] {
        let (env, contract_id) = setup_between(net, net);
        assert_eq!(register_on(&env, &contract_id), Ok(()));
    }
}
