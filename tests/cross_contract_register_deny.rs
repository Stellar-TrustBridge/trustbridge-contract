//! Deterministic cross-contract spoof/fuzz tests for `register` (no nonce added).
//!
//! `register()` has no replay-protecting nonce. That is only a real risk if a
//! sibling contract can ever call `register` on a caller's behalf
//! cross-contract (C2C) — a relaying contract could then replay a captured
//! call. This suite proves that path does not exist today: `register`
//! requires `stellar_address.require_auth()`, and a calling contract executes
//! in its *own* authorization context, so it cannot produce a signature for
//! an address it does not control. A relayed C2C `register` therefore fails
//! closed, the same way C2C calls to the admin-gated export functions already
//! do (see `docs/SECURITY.md` § Cross-Contract Callers and Admin Exports).
//!
//! Per the "don't half-open C2C" scope: this intentionally does **not** add a
//! nonce, and does **not** add any C2C registration surface. If C2C register
//! is ever introduced, replay protection (a nonce) becomes required at that
//! point — see `docs/SECURITY.md` for the explicit ABI statement.

#![cfg(test)]

use soroban_sdk::{contract, contractimpl, testutils::Address as _, Address, Env, String, Vec};

use trustbridge_contract::{ContractError, TrustBridgeContract, TrustBridgeContractClient};

/// Minimal sibling contract that relays a `register` call to the registry,
/// standing in for any future payout/onboarding contract that might try to
/// call `register` cross-contract.
#[contract]
pub struct CallerContract;

#[contractimpl]
impl CallerContract {
    pub fn relay_register(
        env: Env,
        registry: Address,
        username: String,
        on_behalf_of: Address,
        fallback_addresses: Vec<Address>,
    ) {
        let client = TrustBridgeContractClient::new(&env, &registry);
        client.register(&username, &on_behalf_of, &fallback_addresses);
    }
}

fn s(env: &Env, text: &str) -> String {
    String::from_str(env, text)
}

fn deployed_registry(env: &Env) -> (Address, Address) {
    let admin = Address::generate(env);
    let registry_id = env.register(TrustBridgeContract, ());
    env.as_contract(&registry_id, || {
        TrustBridgeContract::initialize(env.clone(), admin.clone()).unwrap();
    });
    (registry_id, admin)
}

/// C2C register is impossible: a relaying contract cannot supply the target
/// address's signature, so the host aborts the invocation for missing auth.
#[test]
#[should_panic]
fn cross_contract_register_on_behalf_of_another_address_is_denied() {
    let env = Env::default();
    let (registry_id, _admin) = deployed_registry(&env);

    let caller_id = env.register(CallerContract, ());
    let caller_client = CallerContractClient::new(&env, &caller_id);
    let victim = Address::generate(&env);

    // No auths mocked. `CallerContract` has no way to authorize on behalf of
    // `victim` for `stellar_address.require_auth()` inside `register`.
    caller_client.relay_register(&registry_id, &s(&env, "octocat"), &victim, &Vec::new(&env));
}

/// Positive control: the identical call path succeeds when the real address
/// owner signs directly, proving the denial above is about cross-contract
/// auth boundaries, not a broken `register`.
#[test]
fn direct_register_by_the_address_owner_still_works() {
    let env = Env::default();
    env.mock_all_auths();
    let (registry_id, _admin) = deployed_registry(&env);

    let owner = Address::generate(&env);
    let client = TrustBridgeContractClient::new(&env, &registry_id);
    client.register(&s(&env, "octocat"), &owner, &Vec::new(&env));

    assert!(client.has_record(&s(&env, "octocat")));
}

/// Deterministic fuzz-style coverage across 32 names, target addresses, and
/// relaying contract addresses. No mock auth authorizes the target, so every
/// attempt must abort at the host auth boundary and leave the registry empty.
#[test]
fn cross_contract_auth_spoof_payload_matrix_is_deterministically_denied() {
    for i in 0u32..32 {
        let env = Env::default();
        let (registry_id, _admin) = deployed_registry(&env);
        let caller_id = env.register(CallerContract, ());
        let caller_client = CallerContractClient::new(&env, &caller_id);
        let victim = Address::generate(&env);

        let payload = if i == 0 {
            String::from_str(&env, "")
        } else if i % 5 == 0 {
            s(&env, "../../octocat")
        } else if i % 7 == 0 {
            s(&env, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        } else {
            s(&env, &format!("user{i}"))
        };

        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            caller_client.relay_register(&registry_id, &payload, &victim, &Vec::new(&env));
        }));

        assert!(result.is_err(), "spoof payload {i} unexpectedly registered");
        let client = TrustBridgeContractClient::new(&env, &registry_id);
        assert_eq!(
            client.get_stats().total,
            0,
            "partial state after payload {i}"
        );
    }
}

/// Malformed, oversized-fallback, and pause guards each fail before a record
/// can be written. This is a separate failure path from missing C2C auth.
#[test]
fn malformed_oversized_and_paused_register_leave_no_partial_state() {
    let env = Env::default();
    env.mock_all_auths();
    let (registry_id, admin) = deployed_registry(&env);
    let owner = Address::generate(&env);

    env.as_contract(&registry_id, || {
        assert_eq!(
            TrustBridgeContract::register(env.clone(), s(&env, ""), owner.clone(), Vec::new(&env),),
            Err(ContractError::InvalidUsername)
        );

        let mut fallbacks = Vec::new(&env);
        for _ in 0..=trustbridge_contract::MAX_FALLBACK_ADDRESSES {
            fallbacks.push_back(Address::generate(&env));
        }
        assert_eq!(
            TrustBridgeContract::register(
                env.clone(),
                s(&env, "valid-user"),
                owner.clone(),
                fallbacks,
            ),
            Err(ContractError::FallbackListFull)
        );

        TrustBridgeContract::set_paused(env.clone(), true, 1).unwrap();
        assert_eq!(
            TrustBridgeContract::register(
                env.clone(),
                s(&env, "valid-user"),
                owner.clone(),
                Vec::new(&env),
            ),
            Err(ContractError::Paused)
        );
    });

    let client = TrustBridgeContractClient::new(&env, &registry_id);
    assert_eq!(client.get_stats().total, 0);
    assert!(!client.has_record(&s(&env, "valid-user")));
    assert!(!admin.to_string().is_empty());
}

/// Helper that creates a verified contributor and rotates their identity
/// address via direct `register`, leaving a live `PENDING_REVERIFY_KEY` entry
/// in persistent storage, then clears all mocked auths so subsequent calls
/// enforce real Soroban host authorization.
fn seed_pending_reverify_user(
    env: &Env,
    registry_id: &Address,
    admin: &Address,
    username: &str,
) -> (Address, Address) {
    let client = TrustBridgeContractClient::new(env, registry_id);
    let old_addr = Address::generate(env);
    let new_addr = Address::generate(env);

    env.mock_all_auths();
    client.register(&s(env, username), &old_addr, &Vec::new(env));
    client.verify(admin, &s(env, username));
    client.register(&s(env, username), &new_addr, &Vec::new(env));
    // Clear mocked auths so all subsequent cross-contract calls hit the real
    // Soroban host authorization boundary.
    env.set_auths(&[]);

    let pending = client.get_pending_reverify_page(&0, &10);
    assert!(
        pending.contains(s(env, username)),
        "expected {username} to have a live PENDING_REVERIFY_KEY entry"
    );
    (old_addr, new_addr)
}

/// Issue #880: Presence of `PENDING_REVERIFY_KEY` storage must never open a
/// cross-contract `register` path for either a brand-new victim or the
/// flagged contributor itself.
#[test]
fn cross_contract_register_denied_with_pending_reverify_storage_present() {
    let env = Env::default();
    let (registry_id, admin) = deployed_registry(&env);
    let (_old_addr, current_owner) =
        seed_pending_reverify_user(&env, &registry_id, &admin, "flagged-user");

    let caller_id = env.register(CallerContract, ());
    let caller_client = CallerContractClient::new(&env, &caller_id);
    let new_victim = Address::generate(&env);
    let attacker = Address::generate(&env);

    // 1. Cross-contract register for a brand-new victim still fails closed.
    let res_new = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        caller_client.relay_register(
            &registry_id,
            &s(&env, "fresh-victim"),
            &new_victim,
            &Vec::new(&env),
        );
    }));
    assert!(
        res_new.is_err(),
        "C2C register for new victim unexpectedly succeeded while reverify storage was present"
    );

    // 2. Cross-contract register trying to hijack the flagged user with an
    //    attacker address fails closed.
    let res_hijack = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        caller_client.relay_register(
            &registry_id,
            &s(&env, "flagged-user"),
            &attacker,
            &Vec::new(&env),
        );
    }));
    assert!(
        res_hijack.is_err(),
        "C2C register hijacking pending-reverify user unexpectedly succeeded"
    );

    // 3. Cross-contract register relaying even the current owner's address for
    //    the flagged user fails closed at host auth.
    let res_relay_owner = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        caller_client.relay_register(
            &registry_id,
            &s(&env, "flagged-user"),
            &current_owner,
            &Vec::new(&env),
        );
    }));
    assert!(
        res_relay_owner.is_err(),
        "C2C register relaying flagged user's owner address unexpectedly succeeded"
    );

    // Registry state and pending-reverify storage remain completely intact.
    let client = TrustBridgeContractClient::new(&env, &registry_id);
    let stats = client.get_stats();
    assert_eq!(stats.total, 1);
    assert_eq!(stats.verified, 0);
    assert!(!client.has_record(&s(&env, "fresh-victim")));
    assert_eq!(
        client
            .get_address(&s(&env, "flagged-user"))
            .map(|r| r.stellar_address),
        Some(current_owner)
    );
    let pending = client.get_pending_reverify_page(&0, &10);
    assert_eq!(pending.len(), 1);
    assert_eq!(pending.get(0), Some(s(&env, "flagged-user")));
}

/// Issue #880: Deterministic spoof matrix across multiple populated
/// `PENDING_REVERIFY_KEY` entries leaves every flagged entry and registry
/// counter untouched.
#[test]
fn cross_contract_spoof_matrix_denied_with_multiple_reverify_entries() {
    let env = Env::default();
    let (registry_id, admin) = deployed_registry(&env);
    let (_old_a, owner_a) = seed_pending_reverify_user(&env, &registry_id, &admin, "alice-flag");
    let (_old_b, owner_b) = seed_pending_reverify_user(&env, &registry_id, &admin, "bob-flag");

    let caller_id = env.register(CallerContract, ());
    let caller_client = CallerContractClient::new(&env, &caller_id);

    for i in 0u32..16 {
        let target = Address::generate(&env);
        let payload = match i % 5 {
            0 => String::from_str(&env, ""),
            1 => s(&env, "alice-flag"),
            2 => s(&env, "bob-flag"),
            3 => s(&env, "../../escape"),
            _ => s(&env, &format!("c2c-user-{i}")),
        };

        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            caller_client.relay_register(&registry_id, &payload, &target, &Vec::new(&env));
        }));
        assert!(
            res.is_err(),
            "C2C spoof payload {i} unexpectedly registered"
        );
    }

    let client = TrustBridgeContractClient::new(&env, &registry_id);
    assert_eq!(client.get_stats().total, 2);
    assert_eq!(
        client
            .get_address(&s(&env, "alice-flag"))
            .map(|r| r.stellar_address),
        Some(owner_a)
    );
    assert_eq!(
        client
            .get_address(&s(&env, "bob-flag"))
            .map(|r| r.stellar_address),
        Some(owner_b)
    );
    let pending = client.get_pending_reverify_page(&0, &10);
    assert_eq!(pending.len(), 2);
    assert!(pending.contains(s(&env, "alice-flag")));
    assert!(pending.contains(s(&env, "bob-flag")));
}

/// Issue #880 positive control & failure-path preservation: direct owner
/// registration still succeeds alongside pending-reverify storage, while
/// malformed/oversized/paused direct calls fail closed without corrupting
/// existing pending-reverify flags.
#[test]
fn direct_register_and_guards_preserve_reverify_storage() {
    let env = Env::default();
    let (registry_id, admin) = deployed_registry(&env);
    let (_old_addr, flagged_owner) =
        seed_pending_reverify_user(&env, &registry_id, &admin, "flagged-user");

    env.mock_all_auths();
    let client = TrustBridgeContractClient::new(&env, &registry_id);
    let direct_owner = Address::generate(&env);

    // Direct owner-signed register succeeds while reverify storage exists.
    client.register(&s(&env, "direct-user"), &direct_owner, &Vec::new(&env));
    assert!(client.has_record(&s(&env, "direct-user")));
    assert_eq!(client.get_stats().total, 2);
    assert!(client
        .get_pending_reverify_page(&0, &10)
        .contains(s(&env, "flagged-user")));

    // Malformed, oversized-fallback, and paused direct register calls fail
    // closed and leave `flagged-user`'s record and reverify flag untouched.
    assert_eq!(
        client.try_register(&s(&env, ""), &direct_owner, &Vec::new(&env)),
        Err(Ok(ContractError::InvalidUsername))
    );

    let mut fallbacks = Vec::new(&env);
    for _ in 0..=trustbridge_contract::MAX_FALLBACK_ADDRESSES {
        fallbacks.push_back(Address::generate(&env));
    }
    assert_eq!(
        client.try_register(&s(&env, "another-user"), &direct_owner, &fallbacks),
        Err(Ok(ContractError::FallbackListFull))
    );

    client.set_paused(&true, &1);
    assert_eq!(
        client.try_register(&s(&env, "another-user"), &direct_owner, &Vec::new(&env)),
        Err(Ok(ContractError::Paused))
    );
    client.unpause(&1);

    assert_eq!(client.get_stats().total, 2);
    assert!(!client.has_record(&s(&env, "another-user")));
    assert_eq!(
        client
            .get_address(&s(&env, "flagged-user"))
            .map(|r| r.stellar_address),
        Some(flagged_owner)
    );
    let pending_before_verify = client.get_pending_reverify_page(&0, &10);
    assert_eq!(pending_before_verify.len(), 1);
    assert_eq!(pending_before_verify.get(0), Some(s(&env, "flagged-user")));

    // Re-verifying clears only the flagged user's pending-reverify storage.
    client.verify(&admin, &s(&env, "flagged-user"));
    assert!(client.get_pending_reverify_page(&0, &10).is_empty());
}
