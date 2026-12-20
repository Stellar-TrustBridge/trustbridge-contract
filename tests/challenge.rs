//! End-to-end tests for the squatter-challenge lifecycle (Issue #214).
//!
//! `start_challenge` / `cancel_challenge` / `complete_challenge` /
//! `get_challenge` shipped with events but no dedicated test file. This suite
//! exercises the full host-level lifecycle, the admin-only auth surface, every
//! error named in the ABI (`ChallengeAlreadyActive`, `ChallengeNotResolvable`,
//! `NoChallengeActive`, `NotRegistered`, `Paused`), and the registry count
//! invariants the challenge flow must preserve (see
//! `docs/REGISTRY_INVARIANTS.md` -> *Challenge-period operations*).

#![cfg(test)]

use soroban_sdk::{
    testutils::{Address as _, Events as _, Ledger as _},
    Address, Env, String, Symbol, TryFromVal, Vec,
};

use trustbridge_contract::{ChallengeRecord, ContractError, TrustBridgeContract};

/// 48h challenge delay, kept in sync with `storage::DEFAULT_CHALLENGE_DELAY_SECS`.
const DEFAULT_CHALLENGE_DELAY_SECS: u64 = 172_800;

fn username(env: &Env, name: &str) -> String {
    String::from_str(env, name)
}

fn setup() -> (Env, Address, Address, Address) {
    let env = Env::default();
    let admin = Address::generate(&env);
    let user = Address::generate(&env);
    let contract_id = env.register(TrustBridgeContract, ());

    env.as_contract(&contract_id, || {
        TrustBridgeContract::initialize(env.clone(), admin.clone()).unwrap();
    });

    (env, admin, user, contract_id)
}

fn register(env: &Env, contract_id: &Address, user: &Address, name: &str) {
    env.mock_all_auths();
    env.as_contract(contract_id, || {
        TrustBridgeContract::register(
            env.clone(),
            username(env, name),
            user.clone(),
            Vec::new(env),
        )
        .unwrap();
    });
}

fn start_challenge(env: &Env, contract_id: &Address, admin: &Address, name: &str) {
    env.mock_all_auths();
    env.as_contract(contract_id, || {
        TrustBridgeContract::start_challenge(env.clone(), admin.clone(), username(env, name))
            .unwrap();
    });
}

fn register_verified_then_change_address(
    env: &Env,
    contract_id: &Address,
    admin: &Address,
    user: &Address,
    name: &str,
) -> Address {
    register(env, contract_id, user, name);

    env.mock_all_auths();
    env.as_contract(contract_id, || {
        TrustBridgeContract::verify(env.clone(), admin.clone(), username(env, name)).unwrap();
    });

    let new_address = Address::generate(env);
    env.mock_all_auths();
    env.as_contract(contract_id, || {
        TrustBridgeContract::register(
            env.clone(),
            username(env, name),
            new_address.clone(),
            Vec::new(env),
        )
        .unwrap();
    });

    new_address
}

fn pending_reverify(env: &Env, contract_id: &Address) -> Vec<String> {
    env.as_contract(contract_id, || {
        TrustBridgeContract::get_pending_reverify(env.clone(), 0, 100).unwrap()
    })
}

/// True when the contract emitted an event whose first topic (the event-type
/// symbol) equals `symbol` — e.g. `"challenge_started_event"`.
fn has_event(env: &Env, contract_id: &Address, symbol: Symbol) -> bool {
    let want = soroban_sdk::xdr::ScVal::try_from_val(env, &symbol.to_val()).unwrap();
    env.events()
        .all()
        .filter_by_contract(contract_id)
        .events()
        .iter()
        .any(|e| match &e.body {
            soroban_sdk::xdr::ContractEventBody::V0(v0) => v0.topics.first() == Some(&want),
        })
}

// ── Happy path ────────────────────────────────────────────────────────────────

/// register → start_challenge → register/rename blocked → complete after the
/// delay → record gone, challenge cleared, counters decremented.
#[test]
fn test_challenge_happy_path_lifecycle() {
    let (env, admin, user, contract_id) = setup();
    register(&env, &contract_id, &user, "octocat");

    // No challenge before `start_challenge`.
    env.as_contract(&contract_id, || {
        assert!(
            TrustBridgeContract::get_challenge(env.clone(), username(&env, "octocat")).is_none()
        );
    });

    start_challenge(&env, &contract_id, &admin, "octocat");

    let started = env.ledger().timestamp();
    env.as_contract(&contract_id, || {
        let challenge: ChallengeRecord =
            TrustBridgeContract::get_challenge(env.clone(), username(&env, "octocat"))
                .expect("challenge must be visible via get_challenge");
        assert_eq!(challenge.challenged_by, admin);
        assert_eq!(challenge.started_at, started);
        assert_eq!(
            challenge.resolve_after,
            started.saturating_add(DEFAULT_CHALLENGE_DELAY_SECS)
        );
    });

    // Re-registration is blocked while the challenge is active.
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::register(
                env.clone(),
                username(&env, "octocat"),
                user.clone(),
                Vec::new(&env),
            ),
            Err(ContractError::ChallengeActive)
        );
    });

    // Rename is blocked while a challenge is open on either name.
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::rename(
                env.clone(),
                user.clone(),
                username(&env, "octocat"),
                username(&env, "octocat2"),
            ),
            Err(ContractError::ChallengeActive)
        );
    });

    // complete_challenge before the resolve window elapses is not resolvable.
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::complete_challenge(
                env.clone(),
                admin.clone(),
                username(&env, "octocat"),
            ),
            Err(ContractError::ChallengeNotResolvable)
        );
    });

    // The rejected completion moved nothing.
    env.as_contract(&contract_id, || {
        let record = TrustBridgeContract::get_address(env.clone(), username(&env, "octocat"))
            .expect("record must survive the rejected completion");
        assert_eq!(record.stellar_address, user);
        assert_eq!(TrustBridgeContract::get_stats(env.clone()).total, 1);
    });

    // Advance the ledger past `resolve_after` and complete.
    env.ledger()
        .set_timestamp(started.saturating_add(DEFAULT_CHALLENGE_DELAY_SECS + 1));

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::complete_challenge(
            env.clone(),
            admin.clone(),
            username(&env, "octocat"),
        )
        .unwrap();
    });

    env.as_contract(&contract_id, || {
        assert!(
            TrustBridgeContract::get_address(env.clone(), username(&env, "octocat")).is_none()
        );
        assert!(
            TrustBridgeContract::get_challenge(env.clone(), username(&env, "octocat")).is_none()
        );
        let stats = TrustBridgeContract::get_stats(env.clone());
        assert_eq!(stats.total, 0);
        assert_eq!(stats.verified, 0);
    });

    // Both the removal and the challenge-completion events were published.
    assert!(has_event(
        &env,
        &contract_id,
        Symbol::new(&env, "challenge_started_event")
    ));
    assert!(has_event(
        &env,
        &contract_id,
        Symbol::new(&env, "removed_event")
    ));
    assert!(has_event(
        &env,
        &contract_id,
        Symbol::new(&env, "challenge_completed_event")
    ));
}

/// The expiry boundary is inclusive: completion fails one second before the
/// deadline and succeeds at the deadline itself.
#[test]
fn test_challenge_expiry_exact_timestamp_boundary() {
    let (env, admin, user, contract_id) = setup();
    register(&env, &contract_id, &user, "boundary");
    start_challenge(&env, &contract_id, &admin, "boundary");
    let resolve_after = env.as_contract(&contract_id, || {
        TrustBridgeContract::get_challenge(env.clone(), username(&env, "boundary"))
            .unwrap()
            .resolve_after
    });

    env.ledger().set_timestamp(resolve_after - 1);
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::complete_challenge(
                env.clone(),
                admin.clone(),
                username(&env, "boundary")
            ),
            Err(ContractError::ChallengeNotResolvable)
        );
        let record = TrustBridgeContract::get_address(env.clone(), username(&env, "boundary"))
            .expect("record must survive the rejected completion");
        assert_eq!(record.stellar_address, user);
    });

    env.ledger().set_timestamp(resolve_after);
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::complete_challenge(
            env.clone(),
            admin.clone(),
            username(&env, "boundary"),
        )
        .unwrap();
        assert!(
            TrustBridgeContract::get_address(env.clone(), username(&env, "boundary")).is_none()
        );
    });
}

#[test]
fn test_challenge_exact_expiry_still_respects_pause() {
    let (env, admin, user, contract_id) = setup();
    register(&env, &contract_id, &user, "pausededge");
    start_challenge(&env, &contract_id, &admin, "pausededge");
    let resolve_after = env.as_contract(&contract_id, || {
        TrustBridgeContract::get_challenge(env.clone(), username(&env, "pausededge"))
            .unwrap()
            .resolve_after
    });
    env.ledger().set_timestamp(resolve_after);
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::pause(env.clone(), 1).unwrap()
    });
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::complete_challenge(
                env.clone(),
                admin.clone(),
                username(&env, "pausededge")
            ),
            Err(ContractError::Paused)
        );
        assert!(
            TrustBridgeContract::get_address(env.clone(), username(&env, "pausededge")).is_some()
        );
    });
}

/// A completed challenge decrements `total` and `verified` exactly like a
/// `remove` of the same record (Issue #214 count invariants).
#[test]
fn test_complete_challenge_decrements_total_and_verified() {
    let (env, admin, user, contract_id) = setup();
    register(&env, &contract_id, &user, "octocat");

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::verify(env.clone(), admin.clone(), username(&env, "octocat")).unwrap();
    });

    env.as_contract(&contract_id, || {
        let stats = TrustBridgeContract::get_stats(env.clone());
        assert_eq!(stats.total, 1);
        assert_eq!(stats.verified, 1);
    });

    let started = env.ledger().timestamp();
    start_challenge(&env, &contract_id, &admin, "octocat");
    env.ledger()
        .set_timestamp(started.saturating_add(DEFAULT_CHALLENGE_DELAY_SECS + 1));

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::complete_challenge(
            env.clone(),
            admin.clone(),
            username(&env, "octocat"),
        )
        .unwrap();
    });

    env.as_contract(&contract_id, || {
        let stats = TrustBridgeContract::get_stats(env.clone());
        assert_eq!(stats.total, 0, "total must decrement on completion");
        assert_eq!(
            stats.verified, 0,
            "verified count must decrement when completing a challenge on a verified record"
        );
        assert_eq!(TrustBridgeContract::get_verified_count(env.clone()), 0);
    });
}

#[test]
fn test_cancel_challenge_preserves_pending_reverify_after_address_change() {
    let (env, admin, user, contract_id) = setup();
    let new_address =
        register_verified_then_change_address(&env, &contract_id, &admin, &user, "octocat");
    let expected_pending = Vec::from_array(&env, [username(&env, "octocat")]);

    assert_eq!(pending_reverify(&env, &contract_id), expected_pending);
    start_challenge(&env, &contract_id, &admin, "octocat");

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::cancel_challenge(
            env.clone(),
            admin.clone(),
            username(&env, "octocat"),
        )
        .unwrap();
    });

    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::get_address(env.clone(), username(&env, "octocat")),
            Some(new_address)
        );
        assert_eq!(TrustBridgeContract::get_stats(env.clone()).verified, 0);
    });
    assert_eq!(pending_reverify(&env, &contract_id), expected_pending);
}

#[test]
fn test_complete_challenge_clears_pending_reverify_after_address_change() {
    let (env, admin, user, contract_id) = setup();
    register_verified_then_change_address(&env, &contract_id, &admin, &user, "octocat");
    assert_eq!(
        pending_reverify(&env, &contract_id),
        Vec::from_array(&env, [username(&env, "octocat")])
    );

    let started = env.ledger().timestamp();
    start_challenge(&env, &contract_id, &admin, "octocat");
    env.ledger()
        .set_timestamp(started.saturating_add(DEFAULT_CHALLENGE_DELAY_SECS + 1));

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::complete_challenge(
            env.clone(),
            admin.clone(),
            username(&env, "octocat"),
        )
        .unwrap();
    });

    env.as_contract(&contract_id, || {
        assert!(
            TrustBridgeContract::get_address(env.clone(), username(&env, "octocat")).is_none()
        );
        assert_eq!(TrustBridgeContract::get_stats(env.clone()).total, 0);
    });
    assert!(pending_reverify(&env, &contract_id).is_empty());
}

// ── Cancel path ───────────────────────────────────────────────────────────────

/// Admin cancels a challenge; the record survives and the username is free for
/// re-registration again.
#[test]
fn test_cancel_challenge_frees_username() {
    let (env, admin, user, contract_id) = setup();
    register(&env, &contract_id, &user, "octocat");
    start_challenge(&env, &contract_id, &admin, "octocat");

    assert!(has_event(
        &env,
        &contract_id,
        Symbol::new(&env, "challenge_started_event")
    ));

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::cancel_challenge(
            env.clone(),
            admin.clone(),
            username(&env, "octocat"),
        )
        .unwrap();
    });

    env.as_contract(&contract_id, || {
        assert!(
            TrustBridgeContract::get_challenge(env.clone(), username(&env, "octocat")).is_none()
        );
        // The record itself is preserved by a cancel.
        assert!(TrustBridgeContract::get_address(env.clone(), username(&env, "octocat")).is_some());
        assert_eq!(TrustBridgeContract::get_stats(env.clone()).total, 1);
    });

    assert!(has_event(
        &env,
        &contract_id,
        Symbol::new(&env, "challenge_cancelled_event")
    ));

    // The name is registrable again after the cancel. A *different* address
    // taking the name over would normally need the old holder's signature
    // (`stellar_address.require_auth` on the existing record's address) — the
    // point here is simply that the challenge lock itself is gone.
    let newcomer = Address::generate(&env);
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::register(
            env.clone(),
            username(&env, "octocat"),
            newcomer.clone(),
            Vec::new(&env),
        )
        .unwrap();
    });

    env.as_contract(&contract_id, || {
        assert_eq!(TrustBridgeContract::get_stats(env.clone()).total, 1);
    });
}

/// The registrant can self-remove during the window; that clears the challenge
/// atomically, so a later complete_challenge finds nothing to complete.
#[test]
fn test_registrant_self_remove_clears_challenge() {
    let (env, admin, user, contract_id) = setup();
    register(&env, &contract_id, &user, "octocat");
    start_challenge(&env, &contract_id, &admin, "octocat");

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::remove(env.clone(), user.clone(), username(&env, "octocat")).unwrap();
    });

    env.as_contract(&contract_id, || {
        assert!(
            TrustBridgeContract::get_challenge(env.clone(), username(&env, "octocat")).is_none()
        );
        assert!(TrustBridgeContract::get_address(env.clone(), username(&env, "octocat")).is_none());
        assert_eq!(TrustBridgeContract::get_stats(env.clone()).total, 0);
    });

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::complete_challenge(
                env.clone(),
                admin.clone(),
                username(&env, "octocat"),
            ),
            Err(ContractError::NoChallengeActive)
        );
    });
}

// ── Failure surface ───────────────────────────────────────────────────────────

#[test]
fn test_start_challenge_twice_returns_challenge_already_active() {
    let (env, admin, user, contract_id) = setup();
    register(&env, &contract_id, &user, "octocat");
    start_challenge(&env, &contract_id, &admin, "octocat");

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::start_challenge(
                env.clone(),
                admin.clone(),
                username(&env, "octocat"),
            ),
            Err(ContractError::ChallengeAlreadyActive)
        );
    });
}

#[test]
fn test_cancel_challenge_without_active_challenge_returns_no_challenge_active() {
    let (env, admin, user, contract_id) = setup();
    register(&env, &contract_id, &user, "octocat");

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::cancel_challenge(
                env.clone(),
                admin.clone(),
                username(&env, "octocat"),
            ),
            Err(ContractError::NoChallengeActive)
        );
    });
}

#[test]
fn test_complete_challenge_without_active_challenge_returns_no_challenge_active() {
    let (env, admin, user, contract_id) = setup();
    register(&env, &contract_id, &user, "octocat");

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::complete_challenge(
                env.clone(),
                admin.clone(),
                username(&env, "octocat"),
            ),
            Err(ContractError::NoChallengeActive)
        );
    });
}

#[test]
fn test_start_challenge_on_unregistered_username_returns_not_registered() {
    let (env, admin, _user, contract_id) = setup();

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::start_challenge(
                env.clone(),
                admin.clone(),
                username(&env, "ghost")
            ),
            Err(ContractError::NotRegistered)
        );
    });
}

// ── Auth ──────────────────────────────────────────────────────────────────────

/// All three mutating challenge entry points are admin-only; a non-admin gets
/// `NotAuthorized` regardless of the underlying challenge state.
#[test]
fn test_challenge_ops_are_admin_only() {
    let (env, admin, user, contract_id) = setup();
    register(&env, &contract_id, &user, "octocat");

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::start_challenge(
                env.clone(),
                user.clone(),
                username(&env, "octocat"),
            ),
            Err(ContractError::NotAuthorized)
        );
        assert_eq!(
            TrustBridgeContract::cancel_challenge(
                env.clone(),
                user.clone(),
                username(&env, "octocat"),
            ),
            Err(ContractError::NotAuthorized)
        );
        assert_eq!(
            TrustBridgeContract::complete_challenge(
                env.clone(),
                user.clone(),
                username(&env, "octocat"),
            ),
            Err(ContractError::NotAuthorized)
        );
    });

    // The rejected calls moved nothing.
    env.as_contract(&contract_id, || {
        assert!(
            TrustBridgeContract::get_challenge(env.clone(), username(&env, "octocat")).is_none()
        );
        assert_eq!(TrustBridgeContract::get_stats(env.clone()).total, 1);
    });

    // `get_challenge` is a public read — a non-admin can see the challenge.
    start_challenge(&env, &contract_id, &admin, "octocat");
    env.as_contract(&contract_id, || {
        assert!(
            TrustBridgeContract::get_challenge(env.clone(), username(&env, "octocat")).is_some()
        );
    });
}

// ── Pause ─────────────────────────────────────────────────────────────────────

/// All three challenge mutators are blocked while the contract is paused.
#[test]
fn test_challenge_ops_blocked_while_paused() {
    let (env, admin, user, contract_id) = setup();
    register(&env, &contract_id, &user, "octocat");

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::pause(env.clone(), 1).unwrap();
    });

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::start_challenge(
                env.clone(),
                admin.clone(),
                username(&env, "octocat"),
            ),
            Err(ContractError::Paused)
        );
        assert_eq!(
            TrustBridgeContract::cancel_challenge(
                env.clone(),
                admin.clone(),
                username(&env, "octocat"),
            ),
            Err(ContractError::Paused)
        );
        assert_eq!(
            TrustBridgeContract::complete_challenge(
                env.clone(),
                admin.clone(),
                username(&env, "octocat"),
            ),
            Err(ContractError::Paused)
        );
    });
}

// ── Challenge reuse prevention (Issue #XYZ) ───────────────────────────────────

#[test]
fn test_consumed_challenge_cannot_be_reused_via_complete() {
    let (env, admin, user, contract_id) = setup();
    register(&env, &contract_id, &user, "octocat");

    // Start challenge
    let started = env.ledger().timestamp();
    start_challenge(&env, &contract_id, &admin, "octocat");

    // Advance past the delay and complete the challenge
    env.ledger()
        .set_timestamp(started.saturating_add(DEFAULT_CHALLENGE_DELAY_SECS + 1));

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::complete_challenge(
            env.clone(),
            admin.clone(),
            username(&env, "octocat"),
        )
        .unwrap();
    });

    // Challenge has been consumed - record and challenge are both gone
    env.as_contract(&contract_id, || {
        assert!(TrustBridgeContract::get_address(env.clone(), username(&env, "octocat")).is_none());
        assert!(
            TrustBridgeContract::get_challenge(env.clone(), username(&env, "octocat")).is_none()
        );
    });

    // Attempting to complete the same challenge again must fail with NoChallengeActive
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::complete_challenge(
                env.clone(),
                admin.clone(),
                username(&env, "octocat"),
            ),
            Err(ContractError::NoChallengeActive),
            "completing a consumed challenge must fail"
        );
    });

    // Attempting to cancel the consumed challenge must also fail
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::cancel_challenge(
                env.clone(),
                admin.clone(),
                username(&env, "octocat"),
            ),
            Err(ContractError::NoChallengeActive),
            "cancelling a consumed challenge must fail"
        );
    });
}

#[test]
fn test_consumed_challenge_cannot_be_reused_via_cancel() {
    let (env, admin, user, contract_id) = setup();
    register(&env, &contract_id, &user, "octocat");

    // Start challenge and immediately cancel it
    start_challenge(&env, &contract_id, &admin, "octocat");

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::cancel_challenge(
            env.clone(),
            admin.clone(),
            username(&env, "octocat"),
        )
        .unwrap();
    });

    // Challenge has been consumed via cancel - record remains but challenge is gone
    env.as_contract(&contract_id, || {
        assert!(TrustBridgeContract::get_address(env.clone(), username(&env, "octocat")).is_some());
        assert!(
            TrustBridgeContract::get_challenge(env.clone(), username(&env, "octocat")).is_none()
        );
    });

    // Attempting to cancel the same challenge again must fail
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::cancel_challenge(
                env.clone(),
                admin.clone(),
                username(&env, "octocat"),
            ),
            Err(ContractError::NoChallengeActive),
            "cancelling a consumed challenge must fail"
        );
    });

    // Attempting to complete the cancelled challenge must also fail
    let started = env.ledger().timestamp();
    env.ledger()
        .set_timestamp(started.saturating_add(DEFAULT_CHALLENGE_DELAY_SECS + 1));

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::complete_challenge(
                env.clone(),
                admin.clone(),
                username(&env, "octocat"),
            ),
            Err(ContractError::NoChallengeActive),
            "completing a cancelled challenge must fail"
        );
    });
}

#[test]
fn test_new_challenge_on_re_registered_username_is_independent() {
    let (env, admin, user1, contract_id) = setup();
    let user2 = Address::generate(&env);

    // User1 registers, challenge completes (removes record)
    register(&env, &contract_id, &user1, "octocat");
    let started1 = env.ledger().timestamp();
    start_challenge(&env, &contract_id, &admin, "octocat");

    env.ledger()
        .set_timestamp(started1.saturating_add(DEFAULT_CHALLENGE_DELAY_SECS + 1));

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::complete_challenge(
            env.clone(),
            admin.clone(),
            username(&env, "octocat"),
        )
        .unwrap();
    });

    // Name is now available. User2 registers the same username.
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::register(
            env.clone(),
            username(&env, "octocat"),
            user2.clone(),
            Vec::new(&env),
        )
        .unwrap();
    });

    // A new challenge can be started on the re-registered username
    let started2 = env.ledger().timestamp();
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::start_challenge(env.clone(), admin.clone(), username(&env, "octocat"))
            .unwrap();
    });

    // This new challenge has its own lifecycle, independent of the previous one
    env.as_contract(&contract_id, || {
        let challenge = TrustBridgeContract::get_challenge(env.clone(), username(&env, "octocat"))
            .expect("new challenge must exist");
        assert_eq!(challenge.started_at, started2);
        assert_eq!(
            challenge.resolve_after,
            started2.saturating_add(DEFAULT_CHALLENGE_DELAY_SECS)
        );
    });

    // Complete the new challenge
    env.ledger()
        .set_timestamp(started2.saturating_add(DEFAULT_CHALLENGE_DELAY_SECS + 1));

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::complete_challenge(
            env.clone(),
            admin.clone(),
            username(&env, "octocat"),
        )
        .unwrap();
    });

    // Both the new record and new challenge are now gone
    env.as_contract(&contract_id, || {
        assert!(TrustBridgeContract::get_address(env.clone(), username(&env, "octocat")).is_none());
        assert!(
            TrustBridgeContract::get_challenge(env.clone(), username(&env, "octocat")).is_none()
        );
        assert_eq!(TrustBridgeContract::get_stats(env.clone()).total, 0);
    });
}

#[test]
fn test_self_remove_during_challenge_clears_challenge() {
    let (env, admin, user, contract_id) = setup();
    register(&env, &contract_id, &user, "octocat");

    // Start challenge
    start_challenge(&env, &contract_id, &admin, "octocat");

    // Registrant self-removes during the challenge window
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::remove(env.clone(), user.clone(), username(&env, "octocat")).unwrap();
    });

    // Both record and challenge are gone
    env.as_contract(&contract_id, || {
        assert!(TrustBridgeContract::get_address(env.clone(), username(&env, "octocat")).is_none());
        assert!(
            TrustBridgeContract::get_challenge(env.clone(), username(&env, "octocat")).is_none()
        );
    });

    // Attempting to complete the challenge now fails because there's no record
    let started = env.ledger().timestamp();
    env.ledger()
        .set_timestamp(started.saturating_add(DEFAULT_CHALLENGE_DELAY_SECS + 1));

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::complete_challenge(
                env.clone(),
                admin.clone(),
                username(&env, "octocat"),
            ),
            Err(ContractError::NoChallengeActive),
            "completing after self-remove must fail with NoChallengeActive"
        );
    });
}
