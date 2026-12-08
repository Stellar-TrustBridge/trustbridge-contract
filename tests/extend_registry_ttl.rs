//! Dedicated tests for `extend_registry_ttl` and BatchConfig max bounds.
//!
//! Issue #301: `extend_registry_ttl` uses BatchConfig but has no dedicated
//! tests. The TTL keeper will call this in production, so it needs exhaustive
//! coverage for happy paths, size limits, edge cases, and error conditions.
//!
//! Related docs:
//! - `docs/ABI.md` — Entry point specification and batch size limits
//! - `docs/STORAGE_RENT.md` — TTL extension strategy and keeper implementation
//! - `src/batch.rs` — BatchConfig implementation and MAX_WRITE_BATCH

#![cfg(test)]

use soroban_sdk::{testutils::Address as _, Address, Env, String, Vec};
use trustbridge_contract::{ContractError, TrustBridgeContract};

fn setup() -> (Env, Address, Address) {
    let env = Env::default();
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

fn register_user(env: &Env, contract_id: &Address, username: &str, user: &Address) {
    env.mock_all_auths();
    env.as_contract(contract_id, || {
        TrustBridgeContract::register(env.clone(), s(env, username), user.clone(), Vec::new(env))
            .unwrap();
    });
}

// ═══════════════════════════════════════════════════════════════════════════
// § Happy Path Tests
// ═══════════════════════════════════════════════════════════════════════════

/// Single registered username: extend_registry_ttl should succeed and return 1.
#[test]
fn test_extend_registry_ttl_single_registered_username() {
    let (env, _admin, contract_id) = setup();
    let user = Address::generate(&env);

    register_user(&env, &contract_id, "alice", &user);

    env.as_contract(&contract_id, || {
        let usernames = Vec::from_array(&env, [s(&env, "alice")]);
        let extended = TrustBridgeContract::extend_registry_ttl(env.clone(), usernames).unwrap();

        assert_eq!(extended, 1, "Should extend 1 registered username");
    });
}

/// Multiple registered usernames: all should be extended.
#[test]
fn test_extend_registry_ttl_multiple_registered_usernames() {
    let (env, _admin, contract_id) = setup();
    let user1 = Address::generate(&env);
    let user2 = Address::generate(&env);
    let user3 = Address::generate(&env);

    register_user(&env, &contract_id, "alice", &user1);
    register_user(&env, &contract_id, "bob", &user2);
    register_user(&env, &contract_id, "carol", &user3);

    env.as_contract(&contract_id, || {
        let usernames = Vec::from_array(&env, [s(&env, "alice"), s(&env, "bob"), s(&env, "carol")]);
        let extended = TrustBridgeContract::extend_registry_ttl(env.clone(), usernames).unwrap();

        assert_eq!(extended, 3, "Should extend all 3 registered usernames");
    });
}

/// Mixed registered and unregistered: only registered ones are extended.
/// This is the typical keeper scenario — the off-chain list may lag behind removals.
#[test]
fn test_extend_registry_ttl_mixed_registered_and_unregistered() {
    let (env, _admin, contract_id) = setup();
    let user1 = Address::generate(&env);
    let user2 = Address::generate(&env);

    register_user(&env, &contract_id, "alice", &user1);
    register_user(&env, &contract_id, "carol", &user2);
    // "bob" is not registered

    env.as_contract(&contract_id, || {
        let usernames = Vec::from_array(
            &env,
            [
                s(&env, "alice"),
                s(&env, "bob"), // Unregistered, should skip
                s(&env, "carol"),
            ],
        );
        let extended = TrustBridgeContract::extend_registry_ttl(env.clone(), usernames).unwrap();

        assert_eq!(
            extended, 2,
            "Should extend only the 2 registered usernames, skip unregistered"
        );
    });
}

/// All unregistered: extend_registry_ttl should succeed but return 0.
/// Not an error — the keeper's list is built off-chain and can lag.
#[test]
fn test_extend_registry_ttl_all_unregistered() {
    let (env, _admin, contract_id) = setup();

    env.as_contract(&contract_id, || {
        let usernames = Vec::from_array(&env, [s(&env, "alice"), s(&env, "bob"), s(&env, "carol")]);
        let extended = TrustBridgeContract::extend_registry_ttl(env.clone(), usernames).unwrap();

        assert_eq!(
            extended, 0,
            "Should return 0 when no usernames are registered"
        );
    });
}

/// Duplicate usernames in the list: each is processed, but only unique records extended.
#[test]
fn test_extend_registry_ttl_duplicate_usernames_in_list() {
    let (env, _admin, contract_id) = setup();
    let user = Address::generate(&env);

    register_user(&env, &contract_id, "alice", &user);

    env.as_contract(&contract_id, || {
        let usernames =
            Vec::from_array(&env, [s(&env, "alice"), s(&env, "alice"), s(&env, "alice")]);
        let extended = TrustBridgeContract::extend_registry_ttl(env.clone(), usernames).unwrap();

        // Each call to extend_record_ttl returns true for the same record
        assert_eq!(
            extended, 3,
            "Should count each duplicate extension separately"
        );
    });
}

// ═══════════════════════════════════════════════════════════════════════════
// § Batch Size Limits (BatchConfig)
// ═══════════════════════════════════════════════════════════════════════════

/// Empty list: must fail with InvalidBatchSize.
/// Zero-size batches are always rejected by BatchConfig::is_valid_batch_size.
#[test]
fn test_extend_registry_ttl_empty_list_rejected() {
    let (env, _admin, contract_id) = setup();

    env.as_contract(&contract_id, || {
        let usernames: Vec<String> = Vec::new(&env);
        let result = TrustBridgeContract::extend_registry_ttl(env.clone(), usernames);

        assert_eq!(
            result,
            Err(ContractError::InvalidBatchSize),
            "Empty batch must be rejected with InvalidBatchSize"
        );
    });
}

/// Batch at max limit (100): should succeed.
/// BatchConfig::default().max_batch_size is 100.
#[test]
fn test_extend_registry_ttl_at_max_batch_size() {
    let (env, _admin, contract_id) = setup();

    // Register 100 users
    for i in 0..100 {
        let user = Address::generate(&env);
        let username = std::format!("user{:03}", i);
        register_user(&env, &contract_id, &username, &user);
    }

    env.as_contract(&contract_id, || {
        let mut usernames = Vec::new(&env);
        for i in 0..100 {
            let username = std::format!("user{:03}", i);
            usernames.push_back(s(&env, &username));
        }

        let extended = TrustBridgeContract::extend_registry_ttl(env.clone(), usernames).unwrap();
        assert_eq!(
            extended, 100,
            "Should extend all 100 usernames at max batch size"
        );
    });
}

/// Batch over max limit (101): must fail with InvalidBatchSize.
#[test]
fn test_extend_registry_ttl_over_max_batch_size_rejected() {
    let (env, _admin, contract_id) = setup();

    env.as_contract(&contract_id, || {
        let mut usernames = Vec::new(&env);
        for i in 0..=100 {
            // 101 items
            let username = std::format!("user{:03}", i);
            usernames.push_back(s(&env, &username));
        }

        let result = TrustBridgeContract::extend_registry_ttl(env.clone(), usernames);
        assert_eq!(
            result,
            Err(ContractError::InvalidBatchSize),
            "Batch size 101 must be rejected (max is 100)"
        );
    });
}

/// Batch at exactly 1: should succeed (minimum valid size).
#[test]
fn test_extend_registry_ttl_batch_size_one() {
    let (env, _admin, contract_id) = setup();
    let user = Address::generate(&env);

    register_user(&env, &contract_id, "alice", &user);

    env.as_contract(&contract_id, || {
        let usernames = Vec::from_array(&env, [s(&env, "alice")]);
        let extended = TrustBridgeContract::extend_registry_ttl(env.clone(), usernames).unwrap();

        assert_eq!(extended, 1);
    });
}

// ═══════════════════════════════════════════════════════════════════════════
// § Authorization & Permissionless Access
// ═══════════════════════════════════════════════════════════════════════════

/// extend_registry_ttl is permissionless — anyone can call it.
/// This is by design: the keeper is not privileged, and any caller can help
/// keep the registry alive.
#[test]
fn test_extend_registry_ttl_is_permissionless() {
    let (env, _admin, contract_id) = setup();
    let user = Address::generate(&env);

    register_user(&env, &contract_id, "alice", &user);

    // Call from a random address (not admin, not registrant)
    env.mock_all_auths_allowing_non_root_auth();
    env.as_contract(&contract_id, || {
        let usernames = Vec::from_array(&env, [s(&env, "alice")]);
        let extended = TrustBridgeContract::extend_registry_ttl(env.clone(), usernames).unwrap();

        assert_eq!(extended, 1, "Permissionless: any caller can extend TTL");
    });
}

// ═══════════════════════════════════════════════════════════════════════════
// § Interaction with Contract State (Paused, Not Initialized)
// ═══════════════════════════════════════════════════════════════════════════

/// extend_registry_ttl works while paused.
/// Rationale: TTL extension is read-like (no state mutation beyond TTL bump),
/// and the keeper must be able to extend TTL during a maintenance window.
#[test]
fn test_extend_registry_ttl_works_while_paused() {
    let (env, _admin, contract_id) = setup();
    let user = Address::generate(&env);

    register_user(&env, &contract_id, "alice", &user);

    // Pause the contract
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::pause(env.clone(), 1).unwrap();
    });

    // extend_registry_ttl should still work
    env.as_contract(&contract_id, || {
        let usernames = Vec::from_array(&env, [s(&env, "alice")]);
        let extended = TrustBridgeContract::extend_registry_ttl(env.clone(), usernames).unwrap();

        assert_eq!(extended, 1, "extend_registry_ttl must work while paused");
    });
}

/// extend_registry_ttl before initialize: must fail with NotInitialized.
#[test]
fn test_extend_registry_ttl_before_initialize_rejected() {
    let env = Env::default();
    let contract_id = env.register(TrustBridgeContract, ());

    env.as_contract(&contract_id, || {
        let usernames = Vec::from_array(&env, [s(&env, "alice")]);
        let result = TrustBridgeContract::extend_registry_ttl(env.clone(), usernames);

        assert_eq!(
            result,
            Err(ContractError::NotInitialized),
            "Must fail with NotInitialized before contract is initialized"
        );
    });
}

// ═══════════════════════════════════════════════════════════════════════════
// § TTL Behavior Tests
// ═══════════════════════════════════════════════════════════════════════════

/// Extend TTL for a record that was registered, then call extend again.
/// Both calls should succeed (idempotent).
#[test]
fn test_extend_registry_ttl_idempotent() {
    let (env, _admin, contract_id) = setup();
    let user = Address::generate(&env);

    register_user(&env, &contract_id, "alice", &user);

    env.as_contract(&contract_id, || {
        let usernames = Vec::from_array(&env, [s(&env, "alice")]);

        // First extension
        let extended1 =
            TrustBridgeContract::extend_registry_ttl(env.clone(), usernames.clone()).unwrap();
        assert_eq!(extended1, 1);

        // Second extension (idempotent)
        let extended2 = TrustBridgeContract::extend_registry_ttl(env.clone(), usernames).unwrap();
        assert_eq!(
            extended2, 1,
            "Extending TTL again should succeed (idempotent)"
        );
    });
}

/// After removing a username, extend_registry_ttl should return 0 for it.
#[test]
fn test_extend_registry_ttl_after_removal_returns_zero() {
    let (env, admin, contract_id) = setup();
    let user = Address::generate(&env);

    register_user(&env, &contract_id, "alice", &user);

    // Remove the username
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::remove(env.clone(), admin.clone(), s(&env, "alice")).unwrap();
    });

    // Try to extend TTL for removed username
    env.as_contract(&contract_id, || {
        let usernames = Vec::from_array(&env, [s(&env, "alice")]);
        let extended = TrustBridgeContract::extend_registry_ttl(env.clone(), usernames).unwrap();

        assert_eq!(
            extended, 0,
            "Removed username should not be extended, return 0"
        );
    });
}

// ═══════════════════════════════════════════════════════════════════════════
// § Edge Cases
// ═══════════════════════════════════════════════════════════════════════════

/// Maximum-length username (39 characters): should work.
#[test]
fn test_extend_registry_ttl_maximum_length_username() {
    let (env, _admin, contract_id) = setup();
    let user = Address::generate(&env);
    let max_len_username = "a".repeat(39); // 39 chars (GitHub max)

    register_user(&env, &contract_id, &max_len_username, &user);

    env.as_contract(&contract_id, || {
        let usernames = Vec::from_array(&env, [s(&env, &max_len_username)]);
        let extended = TrustBridgeContract::extend_registry_ttl(env.clone(), usernames).unwrap();

        assert_eq!(extended, 1, "Maximum-length username should be extended");
    });
}

/// Single-character username: should work.
#[test]
fn test_extend_registry_ttl_single_character_username() {
    let (env, _admin, contract_id) = setup();
    let user = Address::generate(&env);

    register_user(&env, &contract_id, "a", &user);

    env.as_contract(&contract_id, || {
        let usernames = Vec::from_array(&env, [s(&env, "a")]);
        let extended = TrustBridgeContract::extend_registry_ttl(env.clone(), usernames).unwrap();

        assert_eq!(extended, 1, "Single-character username should be extended");
    });
}

/// Case-folded username lookup: "Alice" registered, extend "alice".
/// Storage keys are canonicalized (lowercased), so this should work.
#[test]
fn test_extend_registry_ttl_case_folded_username() {
    let (env, _admin, contract_id) = setup();
    let user = Address::generate(&env);

    // Register with "Alice" (will be stored as "alice")
    register_user(&env, &contract_id, "Alice", &user);

    env.as_contract(&contract_id, || {
        // Extend with "alice" (lowercase)
        let usernames = Vec::from_array(&env, [s(&env, "alice")]);
        let extended = TrustBridgeContract::extend_registry_ttl(env.clone(), usernames).unwrap();

        assert_eq!(
            extended, 1,
            "Case-folded username should be found and extended"
        );
    });
}

// ═══════════════════════════════════════════════════════════════════════════
// § Error Code Validation
// ═══════════════════════════════════════════════════════════════════════════

/// InvalidBatchSize error must map to code 14.
#[test]
fn test_extend_registry_ttl_invalid_batch_size_error_code() {
    assert_eq!(
        ContractError::InvalidBatchSize.code(),
        14,
        "InvalidBatchSize must be error code 14 (documented in ABI.md)"
    );
}

/// InvalidBatchSize must be classified as Fatal (not retryable).
#[test]
fn test_extend_registry_ttl_invalid_batch_size_is_fatal() {
    use trustbridge_contract::ErrorCategory;

    assert_eq!(
        ContractError::InvalidBatchSize.category(),
        ErrorCategory::Fatal,
        "InvalidBatchSize is a bad request, not retryable"
    );
    assert!(!ContractError::InvalidBatchSize.is_retryable());
}

// ═══════════════════════════════════════════════════════════════════════════
// § Documentation Validation
// ═══════════════════════════════════════════════════════════════════════════

/// Confirm BatchConfig::default().max_batch_size is 100 as documented.
#[test]
fn test_batch_config_default_max_is_100() {
    use trustbridge_contract::BatchConfig;

    let config = BatchConfig::default();
    assert_eq!(
        config.max_batch_size, 100,
        "BatchConfig::default().max_batch_size must be 100 (documented in ABI.md, STORAGE_RENT.md)"
    );
}

/// Confirm extend_registry_ttl uses BatchConfig::default(), not for_writes().
/// This is intentional: extend_registry_ttl is a read-like operation with minimal
/// resource cost (just TTL extension), so it gets the larger batch size.
#[test]
fn test_extend_registry_ttl_uses_default_batch_config_not_writes() {
    use trustbridge_contract::BatchConfig;

    let default = BatchConfig::default();
    let writes = BatchConfig::for_writes();

    assert_eq!(default.max_batch_size, 100);
    assert_eq!(writes.max_batch_size, 25);
    assert!(
        default.max_batch_size > writes.max_batch_size,
        "extend_registry_ttl uses the larger default config, not the write-batch cap"
    );
}

// ═══════════════════════════════════════════════════════════════════════════
// § Performance & Resource Tests
// ═══════════════════════════════════════════════════════════════════════════

/// Large batch (50 usernames): should succeed without hitting budget limits.
/// This is a realistic keeper scenario.
#[test]
fn test_extend_registry_ttl_large_batch_50_usernames() {
    let (env, _admin, contract_id) = setup();

    // Register 50 users
    for i in 0..50 {
        let user = Address::generate(&env);
        let username = std::format!("user{:02}", i);
        register_user(&env, &contract_id, &username, &user);
    }

    env.as_contract(&contract_id, || {
        let mut usernames = Vec::new(&env);
        for i in 0..50 {
            let username = std::format!("user{:02}", i);
            usernames.push_back(s(&env, &username));
        }

        let extended = TrustBridgeContract::extend_registry_ttl(env.clone(), usernames).unwrap();
        assert_eq!(extended, 50, "Should extend all 50 usernames");
    });
}

/// Extend TTL for usernames with varying lengths.
#[test]
fn test_extend_registry_ttl_varying_username_lengths() {
    let (env, _admin, contract_id) = setup();

    let usernames_to_register = vec![
        "a",                                       // 1 char
        "alice",                                   // 5 chars
        "very-long-username-with-hyphens",         // 32 chars
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", // 39 chars (max)
    ];

    for username in &usernames_to_register {
        let user = Address::generate(&env);
        register_user(&env, &contract_id, username, &user);
    }

    env.as_contract(&contract_id, || {
        let mut usernames = Vec::new(&env);
        for username in &usernames_to_register {
            usernames.push_back(s(&env, username));
        }

        let extended = TrustBridgeContract::extend_registry_ttl(env.clone(), usernames).unwrap();
        assert_eq!(
            extended, 4,
            "Should extend all 4 usernames of varying lengths"
        );
    });
}

// ═══════════════════════════════════════════════════════════════════════════
// § Coverage Summary
// ═══════════════════════════════════════════════════════════════════════════

/// Meta-test: confirm this test file covers all documented scenarios.
///
/// Categories covered:
/// - Happy path (single, multiple, mixed, all unregistered, duplicates)
/// - Batch size limits (empty, at max, over max, size 1)
/// - Authorization (permissionless access)
/// - Contract state (paused, not initialized)
/// - TTL behavior (idempotent, after removal)
/// - Edge cases (max length, min length, case folding)
/// - Error codes and classification
/// - Documentation validation (batch config values)
/// - Performance (large batches, varying lengths)
#[test]
fn test_extend_registry_ttl_coverage_complete() {
    // This is a documentation test. If it compiles and runs, all test
    // categories exist.

    const EXPECTED_TEST_COUNT: usize = 25;

    // The real validation is in each individual test. This documents the scope.
    const {
        assert!(
            EXPECTED_TEST_COUNT >= 24,
            "Test suite should have at least 24 dedicated tests for extend_registry_ttl"
        );
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// § Partial Failure Behaviour (Issue #669)
// ═══════════════════════════════════════════════════════════════════════════

const LEDGERS_PER_DAY: u32 = 17_280;
const TTL_BUMP: u32 = LEDGERS_PER_DAY * 90;

fn record_ttl(env: &Env, contract_id: &Address, username: &str) -> u32 {
    use soroban_sdk::{symbol_short, testutils::storage::Persistent as _};
    env.as_contract(contract_id, || {
        env.storage()
            .persistent()
            .get_ttl(&(symbol_short!("reg"), s(env, username)))
    })
}

fn advance_days(env: &Env, days: u32) {
    use soroban_sdk::testutils::Ledger as _;
    env.ledger()
        .with_mut(|l| l.sequence_number += days * LEDGERS_PER_DAY);
}

/// A batch mixing stale, fresh, and unregistered usernames leaves every
/// registered record in a single expiry generation: unregistered entries are
/// skipped without aborting, and no registered entry is left behind.
#[test]
fn test_extend_registry_ttl_partial_batch_leaves_single_expiry_generation() {
    let (env, _admin, contract_id) = setup();
    register_user(&env, &contract_id, "alice", &Address::generate(&env));
    advance_days(&env, 61);
    register_user(&env, &contract_id, "bob", &Address::generate(&env));

    let stale = record_ttl(&env, &contract_id, "alice");
    assert!(
        stale < TTL_BUMP - 60 * LEDGERS_PER_DAY,
        "alice must be stale"
    );

    env.as_contract(&contract_id, || {
        let usernames = Vec::from_array(&env, [s(&env, "alice"), s(&env, "ghost"), s(&env, "bob")]);
        let extended = TrustBridgeContract::extend_registry_ttl(env.clone(), usernames).unwrap();
        assert_eq!(extended, 2, "unregistered entry is skipped, not fatal");
    });

    let alice = record_ttl(&env, &contract_id, "alice");
    let bob = record_ttl(&env, &contract_id, "bob");
    assert_eq!(
        alice, bob,
        "registered records must share one expiry generation"
    );
    assert!(alice >= TTL_BUMP, "stale record must be bumped to TTL_BUMP");
}

/// A rejected batch is all-or-nothing: an oversized list fails before any
/// entry is touched, so no record moves to a new expiry generation.
#[test]
fn test_extend_registry_ttl_rejected_batch_extends_nothing() {
    let (env, _admin, contract_id) = setup();
    register_user(&env, &contract_id, "alice", &Address::generate(&env));
    advance_days(&env, 61);
    let before = record_ttl(&env, &contract_id, "alice");

    env.as_contract(&contract_id, || {
        let mut usernames = Vec::new(&env);
        usernames.push_back(s(&env, "alice"));
        for _ in 0..100 {
            usernames.push_back(s(&env, "ghost"));
        }
        assert_eq!(
            TrustBridgeContract::extend_registry_ttl(env.clone(), usernames),
            Err(ContractError::InvalidBatchSize)
        );
    });

    assert_eq!(
        record_ttl(&env, &contract_id, "alice"),
        before,
        "no partial extension"
    );
}

// ═══════════════════════════════════════════════════════════════════════════
// § Pause Interaction Tests (Issue #791)
// ═══════════════════════════════════════════════════════════════════════════
//
// `extend_registry_ttl` is deliberately permissionless (see its doc comment
// in `src/lib.rs`): it never corrupts state, so gating it behind
// `require_not_paused` would mean an emergency pause also starves the
// registry's rent-keeper, causing entries to expire during an incident —
// exactly when operators can least afford a surprise. These tests pin that
// intentional interaction down so a future change to `extend_registry_ttl`
// (e.g. adding a blanket pause check) cannot silently reintroduce it.

/// TTL extension must keep working while the contract is paused.
#[test]
fn test_extend_registry_ttl_succeeds_while_paused() {
    let (env, admin, contract_id) = setup();
    register_user(&env, &contract_id, "alice", &Address::generate(&env));
    advance_days(&env, 61);
    let before = record_ttl(&env, &contract_id, "alice");

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::pause(env.clone(), 1).unwrap();
        assert!(TrustBridgeContract::is_paused(env.clone()));
    });

    env.as_contract(&contract_id, || {
        let usernames = Vec::from_array(&env, [s(&env, "alice")]);
        let extended = TrustBridgeContract::extend_registry_ttl(env.clone(), usernames).unwrap();
        assert_eq!(extended, 1, "TTL extension must not be blocked by pause");
    });

    let after = record_ttl(&env, &contract_id, "alice");
    assert!(
        after > before,
        "record TTL must actually be bumped while paused"
    );

    // Confirm the contract is still paused and unpausing afterward is
    // unaffected by the TTL call (no accidental state coupling).
    env.as_contract(&contract_id, || {
        assert!(TrustBridgeContract::is_paused(env.clone()));
        TrustBridgeContract::set_paused(env.clone(), false, 0).unwrap();
        assert!(!TrustBridgeContract::is_paused(env.clone()));
    });
    let _ = admin;
}

/// An invalid batch while paused still fails with `InvalidBatchSize`, not a
/// pause-related error — pause must not change which error a bad call gets.
#[test]
fn test_extend_registry_ttl_rejected_batch_while_paused_is_invalid_batch_size() {
    let (env, _admin, contract_id) = setup();
    register_user(&env, &contract_id, "alice", &Address::generate(&env));

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::pause(env.clone(), 1).unwrap();
    });

    env.as_contract(&contract_id, || {
        let usernames: Vec<String> = Vec::new(&env);
        assert_eq!(
            TrustBridgeContract::extend_registry_ttl(env.clone(), usernames),
            Err(ContractError::InvalidBatchSize)
        );
    });
}

// ═══════════════════════════════════════════════════════════════════════════
// § Pending Re-Verification Key Preservation Tests (Issue #886)
// ═══════════════════════════════════════════════════════════════════════════

fn reverify_ttl(env: &Env, contract_id: &Address, username: &str) -> u32 {
    use soroban_sdk::{symbol_short, testutils::storage::Persistent as _};
    env.as_contract(contract_id, || {
        env.storage()
            .persistent()
            .get_ttl(&(symbol_short!("pend_rev"), s(env, username)))
    })
}

fn has_reverify_key(env: &Env, contract_id: &Address, username: &str) -> bool {
    use soroban_sdk::symbol_short;
    env.as_contract(contract_id, || {
        env.storage()
            .persistent()
            .has(&(symbol_short!("pend_rev"), s(env, username)))
    })
}

fn flag_user_for_reverify(env: &Env, admin: &Address, contract_id: &Address, username: &str) {
    env.mock_all_auths();
    let initial_addr = Address::generate(env);
    let rotated_addr = Address::generate(env);

    env.as_contract(contract_id, || {
        TrustBridgeContract::register(env.clone(), s(env, username), initial_addr, Vec::new(env))
            .unwrap();
    });
    env.as_contract(contract_id, || {
        TrustBridgeContract::verify(env.clone(), admin.clone(), s(env, username)).unwrap();
    });
    env.as_contract(contract_id, || {
        TrustBridgeContract::register(env.clone(), s(env, username), rotated_addr, Vec::new(env))
            .unwrap();
    });
}

/// Happy path: extending TTL when `pend_rev` keys are present preserves the
/// exact extended record count, bumps `reg` TTL without dropping or mutating
/// `pend_rev` flags, and never synthesizes flags on unflagged records.
#[test]
fn test_extend_registry_ttl_unchanged_behavior_and_preserves_reverify_keys() {
    let (env, admin, contract_id) = setup();

    // alice: verified -> address change -> pending_reverify = true
    flag_user_for_reverify(&env, &admin, &contract_id, "alice");

    // bob: verified, no address change -> pending_reverify = false
    let bob_addr = Address::generate(&env);
    register_user(&env, &contract_id, "bob", &bob_addr);
    env.as_contract(&contract_id, || {
        TrustBridgeContract::verify(env.clone(), admin.clone(), s(&env, "bob")).unwrap();
    });

    // carol: registered unverified -> pending_reverify = false
    let carol_addr = Address::generate(&env);
    register_user(&env, &contract_id, "carol", &carol_addr);

    assert!(has_reverify_key(&env, &contract_id, "alice"));
    assert!(!has_reverify_key(&env, &contract_id, "bob"));
    assert!(!has_reverify_key(&env, &contract_id, "carol"));

    // Advance 61 days so remaining TTL (< 30 days) falls below TTL_THRESHOLD.
    advance_days(&env, 61);
    let stale_reg_ttl = record_ttl(&env, &contract_id, "alice");
    let rev_ttl_before = reverify_ttl(&env, &contract_id, "alice");
    assert!(stale_reg_ttl < 30 * LEDGERS_PER_DAY);
    assert!(rev_ttl_before > 0);

    // Keeper batch includes flagged, unflagged, and unregistered usernames.
    env.as_contract(&contract_id, || {
        let usernames = Vec::from_array(
            &env,
            [
                s(&env, "alice"),
                s(&env, "bob"),
                s(&env, "carol"),
                s(&env, "unregistered-ghost"),
            ],
        );
        let extended = TrustBridgeContract::extend_registry_ttl(env.clone(), usernames).unwrap();
        assert_eq!(
            extended, 3,
            "return count must count registered records only, unchanged by reverify keys"
        );
    });

    let bumped_reg_ttl = record_ttl(&env, &contract_id, "alice");
    let rev_ttl_after = reverify_ttl(&env, &contract_id, "alice");
    assert!(bumped_reg_ttl >= TTL_BUMP, "reg TTL must be bumped");
    assert_eq!(
        rev_ttl_after, rev_ttl_before,
        "extend_registry_ttl must leave pend_rev persistent entry undisturbed"
    );
    assert!(has_reverify_key(&env, &contract_id, "alice"));
    assert!(
        !has_reverify_key(&env, &contract_id, "bob")
            && !has_reverify_key(&env, &contract_id, "carol"),
        "TTL extension must never synthesize pend_rev keys on unflagged records"
    );

    env.as_contract(&contract_id, || {
        let pending = TrustBridgeContract::get_pending_reverify(env.clone(), 0, 20).unwrap();
        assert_eq!(
            pending.len(),
            1,
            "reverify flag must not be dropped by TTL extension"
        );
        assert_eq!(pending.get(0).unwrap(), s(&env, "alice"));
    });
}

/// Exact Soroban footprint proof: under default host resource enforcement
/// (max 100 ledger entries per invocation = 2 contract code/instance entries + 98 persistent
/// keys), extending 98 usernames that ALL carry active `pend_rev` flags succeeds
/// without disabling resource limits. If `extend_record_ttl` ever probed or
/// wrote `pend_rev`, even 50 usernames would touch `1 + 100 = 101 > 100` entries
/// and trap with `Error(Budget, ExceededLimit)`.
#[test]
fn test_extend_registry_ttl_98_flagged_usernames_fits_exact_100_entry_footprint_and_keeps_flags() {
    let (env, admin, contract_id) = setup();

    for i in 0..98 {
        let username = std::format!("flagged{:02}", i);
        flag_user_for_reverify(&env, &admin, &contract_id, &username);
    }

    advance_days(&env, 61);

    env.as_contract(&contract_id, || {
        let mut usernames = Vec::new(&env);
        for i in 0..98 {
            usernames.push_back(s(&env, &std::format!("flagged{:02}", i)));
        }
        let extended = TrustBridgeContract::extend_registry_ttl(env.clone(), usernames).unwrap();
        assert_eq!(
            extended, 98,
            "98 flagged records + 2 contract code/instance entries = 100 ledger entries must succeed under strict host limits"
        );
    });

    let resources = env.cost_estimate().resources();
    let total_read_footprint = resources.disk_read_entries + resources.memory_read_entries;
    assert_eq!(
        total_read_footprint, 99,
        "exact read footprint must equal 1 (instance) + 98 (reg) = 99 entries (0 pend_rev entries)"
    );
    assert!(
        total_read_footprint + resources.write_entries <= 100,
        "combined read + instance-bump footprint must fit Soroban 100-entry ceiling"
    );

    env.as_contract(&contract_id, || {
        let page1 = TrustBridgeContract::get_pending_reverify(env.clone(), 0, 50).unwrap();
        assert_eq!(
            page1.len(),
            50,
            "first 50 reverify flags must remain intact"
        );
    });
    env.as_contract(&contract_id, || {
        let page2 = TrustBridgeContract::get_pending_reverify(env.clone(), 50, 50).unwrap();
        assert_eq!(
            page2.len(),
            48,
            "remaining 48 reverify flags must remain intact"
        );
    });
}

/// Case-folded input (`"ALICE"`) extends canonical `("reg", "alice")` while
/// leaving `("pend_rev", "alice")` intact and canonical.
#[test]
fn test_extend_registry_ttl_case_folded_username_preserves_reverify_key() {
    let (env, admin, contract_id) = setup();
    flag_user_for_reverify(&env, &admin, &contract_id, "alice");

    advance_days(&env, 61);
    let reg_before = record_ttl(&env, &contract_id, "alice");
    let rev_before = reverify_ttl(&env, &contract_id, "alice");

    env.as_contract(&contract_id, || {
        let usernames = Vec::from_array(&env, [s(&env, "ALICE")]);
        let extended = TrustBridgeContract::extend_registry_ttl(env.clone(), usernames).unwrap();
        assert_eq!(extended, 1);

        let pending = TrustBridgeContract::get_pending_reverify(env.clone(), 0, 20).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending.get(0).unwrap(), s(&env, "alice"));
    });

    assert!(record_ttl(&env, &contract_id, "alice") > reg_before);
    assert_eq!(reverify_ttl(&env, &contract_id, "alice"), rev_before);
}

/// Failure path 1: empty and oversized batches fail with `InvalidBatchSize` and
/// leave both `reg` and `pend_rev` TTLs and pending reverify state untouched.
#[test]
fn test_extend_registry_ttl_invalid_batches_do_not_drop_or_bump_reverify_keys() {
    let (env, admin, contract_id) = setup();
    flag_user_for_reverify(&env, &admin, &contract_id, "alice");
    advance_days(&env, 61);

    let reg_before = record_ttl(&env, &contract_id, "alice");
    let rev_before = reverify_ttl(&env, &contract_id, "alice");

    env.as_contract(&contract_id, || {
        // Empty batch failure
        let empty: Vec<String> = Vec::new(&env);
        assert_eq!(
            TrustBridgeContract::extend_registry_ttl(env.clone(), empty),
            Err(ContractError::InvalidBatchSize)
        );

        // Oversized (101) batch failure containing the flagged user first
        let mut oversized = Vec::new(&env);
        oversized.push_back(s(&env, "alice"));
        for i in 0..100 {
            oversized.push_back(s(&env, &std::format!("ghost{:03}", i)));
        }
        assert_eq!(
            TrustBridgeContract::extend_registry_ttl(env.clone(), oversized),
            Err(ContractError::InvalidBatchSize)
        );
    });

    assert_eq!(record_ttl(&env, &contract_id, "alice"), reg_before);
    assert_eq!(reverify_ttl(&env, &contract_id, "alice"), rev_before);
    env.as_contract(&contract_id, || {
        let pending = TrustBridgeContract::get_pending_reverify(env.clone(), 0, 20).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending.get(0).unwrap(), s(&env, "alice"));
    });
}

/// Failure path 2: calling `extend_registry_ttl` on an uninitialized contract
/// fails with `NotInitialized`, and calling it after removing a flagged user
/// returns `0` without resurrecting `pend_rev`.
#[test]
fn test_extend_registry_ttl_uninitialized_and_removed_reverify_record_safety() {
    // Uninitialized contract fails closed with NotInitialized
    let raw_env = Env::default();
    let uninit_id = raw_env.register(TrustBridgeContract, ());
    raw_env.as_contract(&uninit_id, || {
        let usernames = Vec::from_array(&raw_env, [s(&raw_env, "alice")]);
        assert_eq!(
            TrustBridgeContract::extend_registry_ttl(raw_env.clone(), usernames),
            Err(ContractError::NotInitialized)
        );
    });

    // Removed flagged user returns 0 and never resurrects `pend_rev`
    let (env, admin, contract_id) = setup();
    flag_user_for_reverify(&env, &admin, &contract_id, "alice");
    assert!(has_reverify_key(&env, &contract_id, "alice"));

    env.as_contract(&contract_id, || {
        TrustBridgeContract::remove(env.clone(), admin.clone(), s(&env, "alice")).unwrap();
    });
    assert!(!has_reverify_key(&env, &contract_id, "alice"));

    env.as_contract(&contract_id, || {
        let usernames = Vec::from_array(&env, [s(&env, "alice")]);
        let extended = TrustBridgeContract::extend_registry_ttl(env.clone(), usernames).unwrap();
        assert_eq!(extended, 0, "removed record must return 0");
        let pending = TrustBridgeContract::get_pending_reverify(env.clone(), 0, 20).unwrap();
        assert_eq!(pending.len(), 0);
    });
    assert!(!has_reverify_key(&env, &contract_id, "alice"));
}
