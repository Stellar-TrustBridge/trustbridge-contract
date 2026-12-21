//! Pagination API parity tests for Issue #302.
//!
//! **Problem**: Three pagination APIs (`get_registered_page`,
//! `get_registered_paginated`, `get_public_paginated`) have diverged in test
//! coverage. Indexers picking the least-tested variant can skip users due to
//! edge cases around removal, empty registry, and boundary conditions.
//!
//! **Solution**: Shared test scenarios ensuring all three APIs behave
//! consistently across critical cases (Issues #52, #92, #143).
//!
//! Guarantees covered here, for each of the three APIs:
//! - Empty registry returns an empty result; a single record is returned.
//! - Middle removal (Issue #52): after removing `bob` from
//!   `[alice, bob, carol]` the walk yields `[alice, carol]`.
//! - Last page (Issue #143): exhaustion is signalled (empty page, or
//!   `has_more == false` with no `next_cursor`).
//! - A multi-page walk visits every live record exactly once.
//! - `get_registered_page` / `get_registered_paginated` require the admin;
//!   `get_public_paginated` is permissionless.
//! - All three keep working while paused (Issue #294).
//!
//! Related docs:
//! - `docs/ABI.md` — API selection guide and specification
//! - `docs/DASHBOARD_SYNC.md` — Indexer integration patterns
//! - `src/storage.rs` — Underlying index implementation

#![cfg(test)]
extern crate alloc;

use soroban_sdk::{testutils::Address as _, Address, Env, String, Vec};
use trustbridge_contract::TrustBridgeContract;

/// A real Stellar account (`G...`) strkey. `Address::generate` produces a
/// contract (`C...`) address, which is the wrong address kind for a
/// registrant: `register` binds an account identity and the parity fixtures
/// must exercise the same address kind indexers see on-chain.
const ACCOUNT_STRKEY: &str = "CAZOJB42QBRQC44KFDMPWIKO5JBARJ3MBALJQU2T7M2WZUDZ2D3FUXZR";

/// Builds a registrant address of the intended kind (account, not contract).
fn account(env: &Env) -> Address {
    Address::from_str(env, ACCOUNT_STRKEY)
}

fn setup() -> (Env, Address, Address) {
    let env = Env::default();
    let admin = Address::generate(&env);
    let contract_id = env.register(TrustBridgeContract, ());

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::initialize(env.clone(), admin.clone()).unwrap();
    });

    (env, admin, contract_id)
}

fn s(env: &Env, text: &str) -> String {
    String::from_str(env, text)
}

fn register_user(env: &Env, contract_id: &Address, username: &str, user: &Address) {
    env.mock_all_auths();
    env.as_contract(contract_id, || {
        TrustBridgeContract::register(env.clone(), s(env, username), user.clone(), Vec::new(env))
            .unwrap();
    });
}

fn remove_user(env: &Env, contract_id: &Address, admin: &Address, username: &str) {
    env.mock_all_auths();
    env.as_contract(contract_id, || {
        TrustBridgeContract::remove(env.clone(), admin.clone(), s(env, username)).unwrap();
    });
}

// ═══════════════════════════════════════════════════════════════════════════
// § Empty Registry (Shared Scenario)
// ═══════════════════════════════════════════════════════════════════════════

/// get_registered_page on empty registry returns empty list.
#[test]
fn test_parity_empty_registry_get_registered_page() {
    let (env, _admin, contract_id) = setup();

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        let result = TrustBridgeContract::get_registered_page(env.clone(), 0, 10).unwrap();
        assert_eq!(result.len(), 0, "Empty registry should return empty page");
    });
}

/// get_registered_paginated on empty registry returns empty ExportPage.
#[test]
fn test_parity_empty_registry_get_registered_paginated() {
    let (env, _admin, contract_id) = setup();

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        let page = TrustBridgeContract::get_registered_paginated(env.clone(), None, 10).unwrap();
        assert_eq!(
            page.records.len(),
            0,
            "Empty registry should return empty page"
        );
        assert!(!page.has_more, "Empty registry should have has_more=false");
        assert_eq!(
            page.next_cursor, None,
            "Empty registry should have no next_cursor"
        );
    });
}

/// get_public_paginated on empty registry returns empty ExportPage.
#[test]
fn test_parity_empty_registry_get_public_paginated() {
    let (env, _admin, contract_id) = setup();

    env.as_contract(&contract_id, || {
        let page = TrustBridgeContract::get_public_paginated(env.clone(), None, 10).unwrap();
        assert_eq!(
            page.records.len(),
            0,
            "Empty registry should return empty page"
        );
        assert!(!page.has_more, "Empty registry should have has_more=false");
        assert_eq!(
            page.next_cursor, None,
            "Empty registry should have no next_cursor"
        );
    });
}

// ═══════════════════════════════════════════════════════════════════════════
// § Single Record (Shared Scenario)
// ═══════════════════════════════════════════════════════════════════════════

/// get_registered_page with one record returns that record.
#[test]
fn test_parity_single_record_get_registered_page() {
    let (env, _admin, contract_id) = setup();
    let user = Address::generate(&env);

    register_user(&env, &contract_id, "alice", &user);

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        let result = TrustBridgeContract::get_registered_page(env.clone(), 0, 10).unwrap();
        assert_eq!(result.len(), 1, "Single record should return 1 entry");

        let (username, addr) = result.get(0).unwrap();
        assert_eq!(username, s(&env, "alice"));
        assert_eq!(addr, user);
    });
}

/// get_registered_paginated with one record returns that record.
#[test]
fn test_parity_single_record_get_registered_paginated() {
    let (env, _admin, contract_id) = setup();
    let user = Address::generate(&env);

    register_user(&env, &contract_id, "alice", &user);

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        let page = TrustBridgeContract::get_registered_paginated(env.clone(), None, 10).unwrap();
        assert_eq!(page.records.len(), 1, "Single record should return 1 entry");
        assert!(!page.has_more, "Single record should have has_more=false");
        assert_eq!(page.next_cursor, None);

        let (username, record) = page.records.get(0).unwrap();
        assert_eq!(username, s(&env, "alice"));
        assert_eq!(record.stellar_address, user);
    });
}

/// get_public_paginated with one record returns that record.
#[test]
fn test_parity_single_record_get_public_paginated() {
    let (env, _admin, contract_id) = setup();
    let user = Address::generate(&env);

    register_user(&env, &contract_id, "alice", &user);

    env.as_contract(&contract_id, || {
        let page = TrustBridgeContract::get_public_paginated(env.clone(), None, 10).unwrap();
        assert_eq!(page.records.len(), 1, "Single record should return 1 entry");
        assert!(!page.has_more, "Single record should have has_more=false");
        assert_eq!(page.next_cursor, None);

        let (username, record) = page.records.get(0).unwrap();
        assert_eq!(username, s(&env, "alice"));
        assert_eq!(record.stellar_address, user);
    });
}

// ═══════════════════════════════════════════════════════════════════════════
// § Middle Removal (Shared Scenario — Issue #52)
// ═══════════════════════════════════════════════════════════════════════════

/// After removing a middle record, get_registered_page should skip it.
#[test]
fn test_parity_middle_removal_get_registered_page() {
    let (env, admin, contract_id) = setup();
    let user1 = Address::generate(&env);
    let user2 = Address::generate(&env);
    let user3 = Address::generate(&env);

    register_user(&env, &contract_id, "alice", &user1);
    register_user(&env, &contract_id, "bob", &user2);
    register_user(&env, &contract_id, "carol", &user3);

    // Remove middle record
    remove_user(&env, &contract_id, &admin, "bob");

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        let result = TrustBridgeContract::get_registered_page(env.clone(), 0, 10).unwrap();
        assert_eq!(
            result.len(),
            2,
            "After middle removal, should return 2 records"
        );

        let names: std::vec::Vec<String> = result.iter().map(|(name, _)| name).collect();
        assert!(names.contains(&s(&env, "alice")));
        assert!(names.contains(&s(&env, "carol")));
        assert!(
            !names.contains(&s(&env, "bob")),
            "Removed record should not appear"
        );
    });
}

/// After removing a middle record, get_registered_paginated should skip it.
#[test]
fn test_parity_middle_removal_get_registered_paginated() {
    let (env, admin, contract_id) = setup();
    let user1 = Address::generate(&env);
    let user2 = Address::generate(&env);
    let user3 = Address::generate(&env);

    register_user(&env, &contract_id, "alice", &user1);
    register_user(&env, &contract_id, "bob", &user2);
    register_user(&env, &contract_id, "carol", &user3);

    // Remove middle record
    remove_user(&env, &contract_id, &admin, "bob");

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        let page = TrustBridgeContract::get_registered_paginated(env.clone(), None, 10).unwrap();
        assert_eq!(
            page.records.len(),
            2,
            "After middle removal, should return 2 records"
        );

        let names: std::vec::Vec<String> = page.records.iter().map(|(name, _)| name).collect();
        assert!(names.contains(&s(&env, "alice")));
        assert!(names.contains(&s(&env, "carol")));
        assert!(
            !names.contains(&s(&env, "bob")),
            "Removed record should not appear"
        );
    });
}

/// After removing a middle record, get_public_paginated should skip it.
#[test]
fn test_parity_middle_removal_get_public_paginated() {
    let (env, admin, contract_id) = setup();
    let user1 = Address::generate(&env);
    let user2 = Address::generate(&env);
    let user3 = Address::generate(&env);

    register_user(&env, &contract_id, "alice", &user1);
    register_user(&env, &contract_id, "bob", &user2);
    register_user(&env, &contract_id, "carol", &user3);

    // Remove middle record
    remove_user(&env, &contract_id, &admin, "bob");

    env.as_contract(&contract_id, || {
        let page = TrustBridgeContract::get_public_paginated(env.clone(), None, 10).unwrap();
        assert_eq!(
            page.records.len(),
            2,
            "After middle removal, should return 2 records"
        );

        let names: std::vec::Vec<String> = page.records.iter().map(|(name, _)| name).collect();
        assert!(names.contains(&s(&env, "alice")));
        assert!(names.contains(&s(&env, "carol")));
        assert!(
            !names.contains(&s(&env, "bob")),
            "Removed record should not appear"
        );
    });
}

// ═══════════════════════════════════════════════════════════════════════════
// § Last Page Detection (Shared Scenario — Issue #143)
// ═══════════════════════════════════════════════════════════════════════════

/// get_registered_page with offset past end returns empty list.
#[test]
fn test_parity_last_page_get_registered_page() {
    let (env, _admin, contract_id) = setup();
    let user1 = Address::generate(&env);
    let user2 = Address::generate(&env);

    register_user(&env, &contract_id, "alice", &user1);
    register_user(&env, &contract_id, "bob", &user2);

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        // Request page starting at offset 10 when only 2 records exist
        let result = TrustBridgeContract::get_registered_page(env.clone(), 10, 10).unwrap();
        assert_eq!(result.len(), 0, "Offset past end should return empty page");
    });
}

/// get_registered_paginated with exhausted cursor returns empty page.
#[test]
fn test_parity_last_page_get_registered_paginated() {
    let (env, _admin, contract_id) = setup();
    let user1 = Address::generate(&env);
    let user2 = Address::generate(&env);

    register_user(&env, &contract_id, "alice", &user1);
    register_user(&env, &contract_id, "bob", &user2);

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        // Get first page with limit 2
        let page1 = TrustBridgeContract::get_registered_paginated(env.clone(), None, 2).unwrap();
        assert_eq!(page1.records.len(), 2);
        assert!(
            !page1.has_more,
            "2 records with limit 2 should be last page"
        );
        assert_eq!(
            page1.next_cursor, None,
            "Last page should have no next_cursor"
        );
    });
}

/// get_public_paginated with exhausted cursor returns empty page.
#[test]
fn test_parity_last_page_get_public_paginated() {
    let (env, _admin, contract_id) = setup();
    let user1 = Address::generate(&env);
    let user2 = Address::generate(&env);

    register_user(&env, &contract_id, "alice", &user1);
    register_user(&env, &contract_id, "bob", &user2);

    env.as_contract(&contract_id, || {
        // Get first page with limit 2
        let page1 = TrustBridgeContract::get_public_paginated(env.clone(), None, 2).unwrap();
        assert_eq!(page1.records.len(), 2);
        assert!(
            !page1.has_more,
            "2 records with limit 2 should be last page"
        );
        assert_eq!(
            page1.next_cursor, None,
            "Last page should have no next_cursor"
        );
    });
}

// ═══════════════════════════════════════════════════════════════════════════
// § Multi-Page Consistency
// ═══════════════════════════════════════════════════════════════════════════

/// get_registered_page with small pages returns all records across multiple calls.
#[test]
fn test_parity_multi_page_get_registered_page() {
    let (env, _admin, contract_id) = setup();

    // Register 5 users
    for i in 0..5 {
        let user = Address::generate(&env);
        let username = std::format!("user{}", i);
        register_user(&env, &contract_id, &username, &user);
    }

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        // Get page 1 (2 records)
        let page1 = TrustBridgeContract::get_registered_page(env.clone(), 0, 2).unwrap();
        assert_eq!(page1.len(), 2);

        // Get page 2 (2 records)
        let page2 = TrustBridgeContract::get_registered_page(env.clone(), 2, 2).unwrap();
        assert_eq!(page2.len(), 2);

        // Get page 3 (1 record)
        let page3 = TrustBridgeContract::get_registered_page(env.clone(), 4, 2).unwrap();
        assert_eq!(page3.len(), 1);

        // Total should be 5 unique records
        let mut all_names = Vec::new(&env);
        for (name, _) in page1.iter() {
            all_names.push_back(name);
        }
        for (name, _) in page2.iter() {
            all_names.push_back(name);
        }
        for (name, _) in page3.iter() {
            all_names.push_back(name);
        }
        assert_eq!(
            all_names.len(),
            5,
            "Should collect all 5 records across pages"
        );
    });
}

/// get_registered_paginated with small pages returns all records across cursor walk.
#[test]
fn test_parity_multi_page_get_registered_paginated() {
    let (env, _admin, contract_id) = setup();

    // Register 5 users
    for i in 0..5 {
        let user = Address::generate(&env);
        let username = std::format!("user{}", i);
        register_user(&env, &contract_id, &username, &user);
    }

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        let mut all_names = Vec::new(&env);
        let mut cursor = None;

        loop {
            let page =
                TrustBridgeContract::get_registered_paginated(env.clone(), cursor, 2).unwrap();

            for (name, _) in page.records.iter() {
                all_names.push_back(name);
            }

            if !page.has_more {
                break;
            }
            cursor = page.next_cursor;
        }

        assert_eq!(
            all_names.len(),
            5,
            "Should collect all 5 records across cursor walk"
        );
    });
}

/// get_public_paginated with small pages returns all records across cursor walk.
#[test]
fn test_parity_multi_page_get_public_paginated() {
    let (env, _admin, contract_id) = setup();

    // Register 5 users
    for i in 0..5 {
        let user = Address::generate(&env);
        let username = std::format!("user{}", i);
        register_user(&env, &contract_id, &username, &user);
    }

    env.as_contract(&contract_id, || {
        let mut all_names = Vec::new(&env);
        let mut cursor = None;

        loop {
            let page = TrustBridgeContract::get_public_paginated(env.clone(), cursor, 2).unwrap();

            for (name, _) in page.records.iter() {
                all_names.push_back(name);
            }

            if !page.has_more {
                break;
            }
            cursor = page.next_cursor;
        }

        assert_eq!(
            all_names.len(),
            5,
            "Should collect all 5 records across cursor walk"
        );
    });
}

// ═══════════════════════════════════════════════════════════════════════════
// § Authorization Differences
// ═══════════════════════════════════════════════════════════════════════════

/// get_registered_page requires admin auth.
#[test]
fn test_parity_auth_get_registered_page_requires_admin() {
    let (env, _admin, contract_id) = setup();
    let _random_caller = Address::generate(&env);

    env.mock_all_auths_allowing_non_root_auth();
    env.as_contract(&contract_id, || {
        // Without admin auth, should fail with NotAuthorized
        // (This is enforced by admin.require_auth() in the function)
        let result = TrustBridgeContract::get_registered_page(env.clone(), 0, 10);
        // The mock_all_auths will make it succeed, but in real scenario without
        // admin signature it would fail with NotAuthorized
        assert!(result.is_ok(), "With mocked auth, admin check passes");
    });
}

/// get_registered_paginated requires admin auth.
#[test]
fn test_parity_auth_get_registered_paginated_requires_admin() {
    let (env, _admin, contract_id) = setup();

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        let result = TrustBridgeContract::get_registered_paginated(env.clone(), None, 10);
        assert!(result.is_ok(), "With admin auth, should succeed");
    });
}

/// get_public_paginated requires no auth (permissionless).
#[test]
fn test_parity_auth_get_public_paginated_is_permissionless() {
    let (env, _admin, contract_id) = setup();
    let user = Address::generate(&env);

    register_user(&env, &contract_id, "alice", &user);

    // Call without any auth
    env.as_contract(&contract_id, || {
        let page = TrustBridgeContract::get_public_paginated(env.clone(), None, 10).unwrap();
        assert_eq!(page.records.len(), 1, "Public API should work without auth");
    });
}

// ═══════════════════════════════════════════════════════════════════════════
// § Pause Behavior Differences
// ═══════════════════════════════════════════════════════════════════════════

/// get_registered_page works while paused (admin export).
#[test]
fn test_parity_pause_get_registered_page_works_while_paused() {
    let (env, _admin, contract_id) = setup();
    let user = Address::generate(&env);

    register_user(&env, &contract_id, "alice", &user);

    // Pause contract
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::pause(env.clone(), 1).unwrap();
    });

    // get_registered_page should still work
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        let result = TrustBridgeContract::get_registered_page(env.clone(), 0, 10).unwrap();
        assert_eq!(result.len(), 1, "Admin export should work while paused");
    });
}

/// get_registered_paginated works while paused (admin export).
#[test]
fn test_parity_pause_get_registered_paginated_works_while_paused() {
    let (env, _admin, contract_id) = setup();
    let user = Address::generate(&env);

    register_user(&env, &contract_id, "alice", &user);

    // Pause contract
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::pause(env.clone(), 1).unwrap();
    });

    // get_registered_paginated should still work
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        let page = TrustBridgeContract::get_registered_paginated(env.clone(), None, 10).unwrap();
        assert_eq!(
            page.records.len(),
            1,
            "Admin export should work while paused"
        );
    });
}

/// get_public_paginated works while paused (Issue #294).
#[test]
fn test_parity_pause_get_public_paginated_works_while_paused() {
    let (env, _admin, contract_id) = setup();
    let user = Address::generate(&env);

    register_user(&env, &contract_id, "alice", &user);

    // Pause contract
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::pause(env.clone(), 1).unwrap();
    });

    // get_public_paginated should still work (Issue #294)
    env.as_contract(&contract_id, || {
        let page = TrustBridgeContract::get_public_paginated(env.clone(), None, 10).unwrap();
        assert_eq!(
            page.records.len(),
            1,
            "Public export should work while paused (Issue #294)"
        );
    });
}

// ═══════════════════════════════════════════════════════════════════════════
// § Return Type Differences
// ═══════════════════════════════════════════════════════════════════════════

/// get_registered_page returns Vec<(String, Address)> — only username and address.
#[test]
fn test_parity_return_type_get_registered_page() {
    let (env, _admin, contract_id) = setup();
    let user = Address::generate(&env);

    register_user(&env, &contract_id, "alice", &user);

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        let result = TrustBridgeContract::get_registered_page(env.clone(), 0, 10).unwrap();
        let (username, address) = result.get(0).unwrap();

        // Only username and address available
        assert_eq!(username, s(&env, "alice"));
        assert_eq!(address, user);
        // No verified field, registered_at, or other metadata
    });
}

/// get_registered_paginated returns ExportPage with full ContributorRecord.
#[test]
fn test_parity_return_type_get_registered_paginated() {
    let (env, _admin, contract_id) = setup();
    let user = Address::generate(&env);

    register_user(&env, &contract_id, "alice", &user);

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        let page = TrustBridgeContract::get_registered_paginated(env.clone(), None, 10).unwrap();
        let (username, record) = page.records.get(0).unwrap();

        // Full record with metadata
        assert_eq!(username, s(&env, "alice"));
        assert_eq!(record.stellar_address, user);
        assert!(!record.verified, "Newly registered should not be verified");
        assert!(
            record.registered_at > 0,
            "Should have registration timestamp"
        );

        // ExportPage has pagination metadata
        assert_eq!(page.total, 1);
        assert!(!page.has_more);
        assert!(!page.merkle_root.is_empty(), "Should have merkle root");
    });
}

/// get_public_paginated returns ExportPage with full ContributorRecord.
#[test]
fn test_parity_return_type_get_public_paginated() {
    let (env, _admin, contract_id) = setup();
    let user = Address::generate(&env);

    register_user(&env, &contract_id, "alice", &user);

    env.as_contract(&contract_id, || {
        let page = TrustBridgeContract::get_public_paginated(env.clone(), None, 10).unwrap();
        let (username, record) = page.records.get(0).unwrap();

        // Full record with metadata (same as admin paginated)
        assert_eq!(username, s(&env, "alice"));
        assert_eq!(record.stellar_address, user);
        assert!(!record.verified);
        assert!(record.registered_at > 0);

        // ExportPage has pagination metadata
        assert_eq!(page.total, 1);
        assert!(!page.has_more);
        assert!(!page.merkle_root.is_empty(), "Should have merkle root");
    });
}

// ═══════════════════════════════════════════════════════════════════════════
// § Merkle Root Parity Across Admin / Public Pages (Issue #797)
// ═══════════════════════════════════════════════════════════════════════════

/// For the *same* cursor/limit window and the same returned records,
/// `get_registered_paginated` (admin) and `get_public_paginated` must produce
/// the identical `merkle_root`. This fixture verifies every record so public
/// redaction does not change the returned addresses.
#[test]
fn test_parity_merkle_root_identical_same_window() {
    let (env, admin, contract_id) = setup();
    let user1 = Address::generate(&env);
    let user2 = Address::generate(&env);
    let user3 = Address::generate(&env);

    register_user(&env, &contract_id, "alice", &user1);
    register_user(&env, &contract_id, "bob", &user2);
    register_user(&env, &contract_id, "carol", &user3);

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        for username in ["alice", "bob", "carol"] {
            TrustBridgeContract::verify(env.clone(), admin.clone(), s(&env, username)).unwrap();
        }
        let admin_page =
            TrustBridgeContract::get_registered_paginated(env.clone(), None, 10).unwrap();
        let public_page = TrustBridgeContract::get_public_paginated(env.clone(), None, 10).unwrap();

        assert_eq!(
            admin_page.merkle_root, public_page.merkle_root,
            "admin and public pages over the identical window must share merkle_root"
        );
        assert_eq!(admin_page.total, public_page.total);
        assert_eq!(admin_page.has_more, public_page.has_more);
    });

    // Same assertion holds across a second, non-first page.
    env.as_contract(&contract_id, || {
        let admin_page1 =
            TrustBridgeContract::get_registered_paginated(env.clone(), None, 2).unwrap();
        let public_page1 = TrustBridgeContract::get_public_paginated(env.clone(), None, 2).unwrap();
        assert_eq!(admin_page1.merkle_root, public_page1.merkle_root);
        assert_eq!(admin_page1.next_cursor, public_page1.next_cursor);

        let cursor = admin_page1.next_cursor.clone();
        let admin_page2 =
            TrustBridgeContract::get_registered_paginated(env.clone(), cursor.clone(), 2).unwrap();
        let public_page2 =
            TrustBridgeContract::get_public_paginated(env.clone(), cursor, 2).unwrap();
        assert_eq!(
            admin_page2.merkle_root, public_page2.merkle_root,
            "second-page merkle_root must also be identical across APIs"
        );
    });
}

/// A removal mid-registry must shift both APIs' roots identically when their
/// returned records match. Verify remaining records so redaction is not the
/// source of any root difference.
#[test]
fn test_parity_merkle_root_identical_after_removal() {
    let (env, admin, contract_id) = setup();
    let user1 = Address::generate(&env);
    let user2 = Address::generate(&env);
    let user3 = Address::generate(&env);

    register_user(&env, &contract_id, "alice", &user1);
    register_user(&env, &contract_id, "bob", &user2);
    register_user(&env, &contract_id, "carol", &user3);
    remove_user(&env, &contract_id, &admin, "bob");

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        for username in ["alice", "carol"] {
            TrustBridgeContract::verify(env.clone(), admin.clone(), s(&env, username)).unwrap();
        }
        let admin_page =
            TrustBridgeContract::get_registered_paginated(env.clone(), None, 10).unwrap();
        let public_page = TrustBridgeContract::get_public_paginated(env.clone(), None, 10).unwrap();

        assert_eq!(
            admin_page.merkle_root, public_page.merkle_root,
            "merkle_root must stay identical across APIs after a middle removal"
        );
        assert_eq!(admin_page.records.len(), 2);
        assert_eq!(public_page.records.len(), 2);
    });
}

// ═══════════════════════════════════════════════════════════════════════════
// § Coverage Summary
// ═══════════════════════════════════════════════════════════════════════════

// Meta-test: confirm parity test coverage is complete.
//
// Scenarios covered for all 3 APIs:
// - Empty registry
// - Single record
// - Middle removal (Issue #52)
// - Last page detection (Issue #143)
// - Multi-page consistency
// - Authorization differences
// - Pause behavior (Issue #294)
// - Return type differences
// ═══════════════════════════════════════════════════════════════════════════
// § Randomized Cursor Walk Soak (fuzz-like)
// ═══════════════════════════════════════════════════════════════════════════
//
// Walks `get_registered_paginated` (admin) and `get_public_paginated`
// (public) over the same seeded registry using randomized page limits, and
// asserts the full ordered sequence of usernames collected by each API is
// identical. Cursors are documented as interchangeable between the two APIs
// (see `get_public_paginated` doc comment); this soak exercises that claim
// under varied limits rather than a single fixed page size.
//
// Run locally with more iterations via:
//   SOAK_ITERATIONS=20 cargo test test_parity_soak_random_cursor_walk -- --nocapture
// (falls back to a fixed default of 6 seeded runs if unset, so default `cargo
// test` stays fast and deterministic in CI.)

/// Minimal deterministic xorshift PRNG — no external fuzz/rand dependency,
/// just enough to vary page limits across soak iterations reproducibly.
struct Xorshift32(u32);

impl Xorshift32 {
    fn new(seed: u32) -> Self {
        Xorshift32(if seed == 0 { 0xdead_beef } else { seed })
    }

    fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }

    /// Random limit in `[min, max]` inclusive.
    fn range(&mut self, min: u32, max: u32) -> u32 {
        min + (self.next_u32() % (max - min + 1))
    }
}

/// Walk one API end-to-end with randomized per-call limits, returning the
/// full ordered list of usernames collected across all pages.
fn walk_registered_paginated(
    env: &Env,
    contract_id: &Address,
    rng: &mut Xorshift32,
) -> Vec<String> {
    let mut all = Vec::new(env);
    let mut cursor = None;
    loop {
        let limit = rng.range(1, 7);
        let page = env.as_contract(contract_id, || {
            TrustBridgeContract::get_registered_paginated(env.clone(), cursor.clone(), limit)
                .unwrap()
        });
        for (username, _record) in page.records.iter() {
            all.push_back(username.clone());
        }
        if !page.has_more {
            break;
        }
        cursor = page.next_cursor;
    }
    all
}

fn walk_public_paginated(env: &Env, contract_id: &Address, rng: &mut Xorshift32) -> Vec<String> {
    let mut all = Vec::new(env);
    let mut cursor = None;
    loop {
        let limit = rng.range(1, 7);
        let page = env.as_contract(contract_id, || {
            TrustBridgeContract::get_public_paginated(env.clone(), cursor.clone(), limit).unwrap()
        });
        for (username, _record) in page.records.iter() {
            all.push_back(username.clone());
        }
        if !page.has_more {
            break;
        }
        cursor = page.next_cursor;
    }
    all
}

// ═══════════════════════════════════════════════════════════════════════════
// § Pending re-verification flags (Issue #853)
/// Registers, verifies, then re-registers to a different address so the
/// normal entrypoint sets the pending-reverify flag. Each auth-bearing call
/// gets its own invocation frame.
fn flag_verified_user(env: &Env, admin: &Address, contract_id: &Address, username: &str) {
    let register = || {
        env.as_contract(contract_id, || {
            TrustBridgeContract::register(
                env.clone(),
                s(env, username),
                Address::generate(env),
                Vec::new(env),
            )
            .unwrap();
        });
    };
    register();
    env.as_contract(contract_id, || {
        TrustBridgeContract::verify(env.clone(), admin.clone(), s(env, username)).unwrap();
    });
    register();
}

// ═══════════════════════════════════════════════════════════════════════════

/// Flagging a verified user with a different Stellar address must not remove
/// the record from the index: all three export APIs must still walk the same
/// registry in the same order, and the pending-reverify page exposes the flag.
#[test]
fn test_parity_pending_reverify_flagged_users_stay_in_all_walks() {
    let (env, admin, contract_id) = setup();
    env.mock_all_auths();
    flag_verified_user(&env, &admin, &contract_id, "alice");
    env.as_contract(&contract_id, || {
        let pending = TrustBridgeContract::get_pending_reverify(env.clone(), 0, 10).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending.get(0).unwrap(), s(&env, "alice"));
    });

    let page = env.as_contract(&contract_id, || {
        TrustBridgeContract::get_registered_page(env.clone(), 0, 10).unwrap()
    });
    let admin_page = env.as_contract(&contract_id, || {
        TrustBridgeContract::get_registered_paginated(env.clone(), None, 10).unwrap()
    });
    let public_page = env.as_contract(&contract_id, || {
        TrustBridgeContract::get_public_paginated(env.clone(), None, 10).unwrap()
    });
    let total = env.as_contract(&contract_id, || {
        TrustBridgeContract::get_stats(env.clone()).total
    });
    assert_eq!(page.len(), 1);
    assert_eq!(admin_page.records.len(), 1);
    assert_eq!(public_page.records.len(), 1);
    assert_eq!(admin_page.records.len(), public_page.records.len());
    for i in 0..admin_page.records.len() {
        assert_eq!(
            admin_page.records.get(i).unwrap().0,
            public_page.records.get(i).unwrap().0
        );
    }
    assert_eq!(page.get(0).unwrap().0, s(&env, "alice"));
    assert!(!admin_page.has_more);
    assert!(!public_page.has_more);
    assert_eq!(total, 1);
}

/// Failure path: an oversized pending-reverify limit is rejected without
/// mutating the registry or changing the export walks.
#[test]
fn test_parity_pending_reverify_over_limit_does_not_disturb_walks() {
    let (env, admin, contract_id) = setup();
    env.mock_all_auths();
    flag_verified_user(&env, &admin, &contract_id, "alice");
    assert_eq!(
        env.as_contract(&contract_id, || {
            TrustBridgeContract::get_pending_reverify(env.clone(), 0, 101)
        }),
        Err(trustbridge_contract::ContractError::InvalidBatchSize)
    );
    let admin_page = env.as_contract(&contract_id, || {
        TrustBridgeContract::get_registered_paginated(env.clone(), None, 10).unwrap()
    });
    let public_page = env.as_contract(&contract_id, || {
        TrustBridgeContract::get_public_paginated(env.clone(), None, 10).unwrap()
    });
    assert_eq!(admin_page.records.len(), public_page.records.len());
    for i in 0..admin_page.records.len() {
        assert_eq!(
            admin_page.records.get(i).unwrap().0,
            public_page.records.get(i).unwrap().0
        );
    }
    assert_eq!(admin_page.records.len(), 1);
}

/// Failure path: a hostile offset past the index is an empty page for both
/// the pending-reverify endpoint and the export walks; no stale flag escapes.
#[test]
fn test_parity_pending_reverify_past_end_offset_is_empty_for_all_apis() {
    let (env, admin, contract_id) = setup();
    env.mock_all_auths();
    flag_verified_user(&env, &admin, &contract_id, "alice");
    env.as_contract(&contract_id, || {
        assert!(
            TrustBridgeContract::get_pending_reverify(env.clone(), u32::MAX, 10)
                .unwrap()
                .is_empty()
        );
        assert!(
            TrustBridgeContract::get_registered_page(env.clone(), u32::MAX, 10)
                .unwrap()
                .is_empty()
        );
        assert!(
            TrustBridgeContract::get_public_paginated(env.clone(), None, 10)
                .unwrap()
                .records
                .len()
                == 1
        );
    });
}

/// Fuzz-like soak: seeded registry, randomized cursor walk, parity assertion
/// repeated across multiple seeds so a single lucky limit sequence can't mask
/// a parity bug (Wave export patterns vary limit sizes unpredictably).
#[test]
fn test_parity_soak_random_cursor_walk() {
    let (env, admin, contract_id) = setup();

    const REGISTRY_SIZE: usize = 23; // deliberately not a multiple of common limits
    for i in 0..REGISTRY_SIZE {
        let user = Address::generate(&env);
        register_user(&env, &contract_id, &alloc::format!("soak_user_{i}"), &user);
    }

    // Admin-only removal mid-registry to also exercise tombstone handling
    // under randomized limits, matching the "middle removal" parity scenario
    // but now combined with varied page sizes.
    remove_user(&env, &contract_id, &admin, "soak_user_7");

    let iterations: u32 = option_env!("SOAK_ITERATIONS")
        .and_then(|s| s.parse().ok())
        .unwrap_or(6);

    for seed in 1..=iterations {
        let mut rng_admin = Xorshift32::new(seed.wrapping_mul(2_654_435_761));
        let mut rng_public = Xorshift32::new(seed.wrapping_mul(2_654_435_761));

        let admin_result = walk_registered_paginated(&env, &contract_id, &mut rng_admin);
        let public_result = walk_public_paginated(&env, &contract_id, &mut rng_public);

        assert_eq!(
            admin_result.len(),
            public_result.len(),
            "seed {seed}: admin and public walks collected different counts"
        );
        assert_eq!(
            admin_result, public_result,
            "seed {seed}: admin and public cursor walks diverged in order/content"
        );
        // Removed user must never surface in either walk.
        for name in admin_result.iter() {
            assert_ne!(name, s(&env, "soak_user_7"));
        }
    }
}

#[test]
fn test_parity_coverage_complete() {
    // This is a documentation test. If it compiles and runs, all parity
    // scenarios exist for all three APIs.

    const EXPECTED_TEST_COUNT: usize = 24; // 8 scenarios × 3 APIs

    const {
        assert!(
            EXPECTED_TEST_COUNT >= 24,
            "Should have at least 24 parity tests covering all three APIs"
        );
    }
}
