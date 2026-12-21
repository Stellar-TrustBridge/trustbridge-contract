//! Automated proof for the dashboard consumer flow documented in
//! docs/DASHBOARD_SYNC.md (Issue #866): one paginated, auth-free,
//! pause-exempt `get_pending_reverify(offset, limit)` endpoint, sparse
//! canonical-name pages, and stable failure codes.
//!
//! The second half (Issue #1077) drives the clamping
//! `get_pending_reverify_page(offset, limit)` entrypoint through the generated
//! `TrustBridgeContractClient`: only flagged names, `limit` capped at
//! `MAX_PAGE_LIMIT`, empty past-end pages, stable repeated reads, reads while
//! paused, and `NetworkMismatch` / `NotInitialized` failures.
//!
//! Run with `cargo test --test dashboard_pending_reverify`.

#![cfg(test)]

use soroban_sdk::{
    testutils::{Address as _, Ledger as _},
    Address, Env, String, Vec,
};
use trustbridge_contract::{ContractError, TrustBridgeContract, TrustBridgeContractClient};

fn setup() -> (Env, Address, Address) {
    let env = Env::default();
    env.mock_all_auths();
    let admin = Address::generate(&env);
    let contract_id = env.register(TrustBridgeContract, ());
    env.as_contract(&contract_id, || {
        TrustBridgeContract::initialize(env.clone(), admin.clone()).unwrap();
    });
    (env, admin, contract_id)
}

fn s(env: &Env, text: &str) -> String {
    String::from_str(env, text)
}

fn register(env: &Env, contract_id: &Address, name: &str) {
    env.as_contract(contract_id, || {
        TrustBridgeContract::register(
            env.clone(),
            s(env, name),
            Address::generate(env),
            Vec::new(env),
        )
        .unwrap();
    });
}

/// Register (create) → verify → re-register at a new address sets `pend_rev`.
fn flag_reverify(env: &Env, contract_id: &Address, admin: &Address, name: &str) {
    register(env, contract_id, name);
    env.as_contract(contract_id, || {
        TrustBridgeContract::verify(env.clone(), admin.clone(), s(env, name)).unwrap();
    });
    register(env, contract_id, name);
}

fn pending(env: &Env, contract_id: &Address, offset: u32, limit: u32) -> Vec<String> {
    env.as_contract(contract_id, || {
        TrustBridgeContract::get_pending_reverify(env.clone(), offset, limit).unwrap()
    })
}

/// Happy path: walk sparse pages to `get_stats().total`, read while paused,
/// then confirm `verify` drops the name from the queue.
#[test]
fn page_walk_is_sparse_pause_exempt_and_clears_on_verify() {
    let (env, admin, contract_id) = setup();
    for name in ["alice", "bob", "carol", "dave"] {
        register(&env, &contract_id, name);
    }
    flag_reverify(&env, &contract_id, &admin, "alice");
    flag_reverify(&env, &contract_id, &admin, "dave");

    let total = env.as_contract(&contract_id, || {
        TrustBridgeContract::get_stats(env.clone()).total
    });
    assert_eq!(total, 4);

    assert_eq!(
        pending(&env, &contract_id, 0, 2),
        Vec::from_array(&env, [s(&env, "alice")])
    );
    assert_eq!(
        pending(&env, &contract_id, 2, 2),
        Vec::from_array(&env, [s(&env, "dave")])
    );
    assert!(
        pending(&env, &contract_id, total, 2).is_empty(),
        "past-end page is empty"
    );

    // Paused/frozen contract: the dashboard read still works.
    env.as_contract(&contract_id, || {
        TrustBridgeContract::pause(env.clone(), 1).unwrap();
    });
    assert_eq!(
        pending(&env, &contract_id, 0, 100),
        Vec::from_array(&env, [s(&env, "alice"), s(&env, "dave")])
    );
    env.as_contract(&contract_id, || {
        TrustBridgeContract::unpause(env.clone(), 4).unwrap();
    });

    env.as_contract(&contract_id, || {
        TrustBridgeContract::verify(env.clone(), admin.clone(), s(&env, "alice")).unwrap();
    });
    assert_eq!(
        pending(&env, &contract_id, 0, 100),
        Vec::from_array(&env, [s(&env, "dave")])
    );
}

/// Failure path 1: an oversized limit is rejected with `InvalidBatchSize`
/// (it is NOT clamped like export pages); `limit == 0` uses the default.
#[test]
fn oversized_limit_is_rejected_and_zero_uses_default() {
    let (env, _admin, contract_id) = setup();
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::get_pending_reverify(env.clone(), 0, 101),
            Err(ContractError::InvalidBatchSize)
        );
        assert!(TrustBridgeContract::get_pending_reverify(env.clone(), 0, 0)
            .unwrap()
            .is_empty());
    });
}

/// Failure path 2: an uninitialized deployment reports `NotInitialized`, so
/// dashboards never mistake a wrong contract ID/network for an empty queue.
#[test]
fn uninitialized_deployment_is_rejected() {
    let env = Env::default();
    let contract_id = env.register(TrustBridgeContract, ());
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::get_pending_reverify(env.clone(), 0, 10),
            Err(ContractError::NotInitialized)
        );
    });
}

// ── get_pending_reverify_page via the contract client (Issue #1077) ─────────

/// Mirrors `storage::MAX_PAGE_LIMIT` (crate-private), documented as `100`.
const MAX_PAGE_LIMIT: u32 = 100;

fn client_setup<'a>() -> (Env, TrustBridgeContractClient<'a>, Address) {
    let env = Env::default();
    env.mock_all_auths();
    let client = TrustBridgeContractClient::new(&env, &env.register(TrustBridgeContract, ()));
    let admin = Address::generate(&env);
    client.initialize(&admin);
    (env, client, admin)
}

fn client_register(env: &Env, client: &TrustBridgeContractClient, name: &str) {
    client.register(&s(env, name), &Address::generate(env), &Vec::new(env));
}

/// Register → verify → re-register at a new address sets `pend_rev`.
fn client_flag(env: &Env, client: &TrustBridgeContractClient, admin: &Address, name: &str) {
    client_register(env, client, name);
    client.verify(admin, &s(env, name));
    client_register(env, client, name);
}

fn names(env: &Env, list: &[&str]) -> Vec<String> {
    let mut out = Vec::new(env);
    for n in list {
        out.push_back(s(env, n));
    }
    out
}

/// Happy path: unflagged, verified-in-place and re-verified names are never
/// listed; flagged names come back in index order, and the clamping page
/// agrees with the strict `get_pending_reverify` read.
#[test]
fn page_client_returns_only_flagged_usernames() {
    let (env, client, admin) = client_setup();
    client_register(&env, &client, "plain");
    client_register(&env, &client, "verified");
    client.verify(&admin, &s(&env, "verified"));
    client_flag(&env, &client, &admin, "flagged-one");
    client_flag(&env, &client, &admin, "cleared");
    client.verify(&admin, &s(&env, "cleared"));
    client_flag(&env, &client, &admin, "flagged-two");

    let expected = names(&env, &["flagged-one", "flagged-two"]);
    assert_eq!(client.get_pending_reverify_page(&0, &10), expected);
    assert_eq!(client.get_pending_reverify(&0, &10), expected);

    // `limit` bounds the number of names returned, in index order.
    assert_eq!(
        client.get_pending_reverify_page(&0, &1),
        names(&env, &["flagged-one"])
    );
    // `limit == 0` returns an empty page rather than a default-sized one.
    assert!(client.get_pending_reverify_page(&0, &0).is_empty());
}

/// An oversized `limit` is clamped to `MAX_PAGE_LIMIT` (unlike
/// `get_pending_reverify`, which rejects it with `InvalidBatchSize`).
#[test]
fn page_client_limit_is_capped_at_max_page_limit() {
    let (env, client, admin) = client_setup();
    let total = MAX_PAGE_LIMIT + 5;
    let all: std::vec::Vec<std::string::String> =
        (0..total).map(|i| std::format!("user{i:03}")).collect();
    for name in &all {
        client_flag(&env, &client, &admin, name);
    }
    assert_eq!(client.get_stats().total, total);

    let full = client.get_pending_reverify_page(&0, &MAX_PAGE_LIMIT);
    assert_eq!(full.len(), MAX_PAGE_LIMIT);
    assert_eq!(full.get(0).unwrap(), s(&env, &all[0]));
    assert_eq!(
        full.get(MAX_PAGE_LIMIT - 1).unwrap(),
        s(&env, &all[(MAX_PAGE_LIMIT - 1) as usize])
    );

    for oversized in [MAX_PAGE_LIMIT + 1, MAX_PAGE_LIMIT + 50, u32::MAX] {
        assert_eq!(
            client.get_pending_reverify_page(&0, &oversized),
            full,
            "limit {oversized} must clamp to MAX_PAGE_LIMIT"
        );
    }
    assert_eq!(
        client.try_get_pending_reverify(&0, &(MAX_PAGE_LIMIT + 1)),
        Err(Ok(ContractError::InvalidBatchSize))
    );

    // The tail past the first full page is still reachable by offset.
    let tail = client.get_pending_reverify_page(&MAX_PAGE_LIMIT, &MAX_PAGE_LIMIT);
    assert_eq!(tail.len(), total - MAX_PAGE_LIMIT);
    assert_eq!(tail.get(0).unwrap(), s(&env, &all[MAX_PAGE_LIMIT as usize]));
}

/// An `offset` at or past the end of the index returns an empty page, never
/// an error — including an empty registry and `u32::MAX`.
#[test]
fn page_client_offset_past_end_returns_empty_page() {
    let (env, client, admin) = client_setup();
    assert!(client.get_pending_reverify_page(&0, &10).is_empty());

    client_flag(&env, &client, &admin, "alice");
    client_flag(&env, &client, &admin, "bob");
    let total = client.get_stats().total;
    assert_eq!(total, 2);

    for offset in [total, total + 1, 1_000, u32::MAX] {
        assert!(
            client.get_pending_reverify_page(&offset, &10).is_empty(),
            "offset {offset} past the end must return an empty page"
        );
        assert!(client
            .get_pending_reverify_page(&offset, &MAX_PAGE_LIMIT)
            .is_empty());
    }
    assert_eq!(
        client.get_pending_reverify_page(&(total - 1), &10),
        names(&env, &["bob"])
    );
}

/// Repeated reads return the same page and change no state.
#[test]
fn page_client_repeated_reads_are_stable() {
    let (env, client, admin) = client_setup();
    for name in ["alice", "bob", "carol"] {
        client_register(&env, &client, name);
    }
    client_flag(&env, &client, &admin, "dave");
    client_flag(&env, &client, &admin, "erin");

    let stats_before = client.get_stats();
    let verified_before = client.get_verified_count();
    let first = client.get_pending_reverify_page(&0, &10);
    assert_eq!(first, names(&env, &["dave", "erin"]));
    for _ in 0..5 {
        assert_eq!(client.get_pending_reverify_page(&0, &10), first);
    }
    assert_eq!(client.get_stats(), stats_before);
    assert_eq!(client.get_verified_count(), verified_before);
}

/// Documented as working while paused: both the admin pause and the guardian
/// emergency pause leave the read available while writes are refused.
#[test]
fn page_client_reads_while_paused_and_emergency_paused() {
    let (env, client, admin) = client_setup();
    client_flag(&env, &client, &admin, "alice");
    client_register(&env, &client, "bob");
    let expected = names(&env, &["alice"]);

    client.pause(&1);
    assert!(client.is_paused());
    assert_eq!(
        client.try_verify(&admin, &s(&env, "alice")),
        Err(Ok(ContractError::Paused))
    );
    assert_eq!(client.get_pending_reverify_page(&0, &10), expected);
    client.unpause(&4);

    client.emergency_pause(&admin);
    assert!(client.is_emergency_paused());
    assert_eq!(client.get_pending_reverify_page(&0, &10), expected);
}

/// Failure path: state replayed onto a different network is rejected with
/// `NetworkMismatch` (code 30) instead of returning a misleading page.
#[test]
fn page_client_rejects_network_mismatch() {
    let (env, client, admin) = client_setup();
    client_flag(&env, &client, &admin, "alice");
    assert_eq!(
        client.get_pending_reverify_page(&0, &10),
        names(&env, &["alice"])
    );

    env.ledger().with_mut(|li| li.network_id = [0xAB; 32]);
    assert_eq!(
        client.try_get_pending_reverify_page(&0, &10),
        Err(Ok(ContractError::NetworkMismatch))
    );
    assert_eq!(
        client.try_get_pending_reverify_page(&u32::MAX, &u32::MAX),
        Err(Ok(ContractError::NetworkMismatch))
    );
}

/// Failure path: an uninitialized deployment reports `NotInitialized` rather
/// than an empty queue.
#[test]
fn page_client_rejects_uninitialized_deployment() {
    let env = Env::default();
    let client = TrustBridgeContractClient::new(&env, &env.register(TrustBridgeContract, ()));
    assert_eq!(
        client.try_get_pending_reverify_page(&0, &10),
        Err(Ok(ContractError::NotInitialized))
    );
}
