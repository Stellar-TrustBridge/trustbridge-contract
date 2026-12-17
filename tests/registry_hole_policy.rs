//! Property test for the flat/chunked username index membership invariant.
//!
//! The existing `compact_index` tests (`tests/integration.rs`) are all
//! scenario-based: they build one specific registry shape and assert one
//! specific outcome. None of them state the general "iff" property that
//! actually defines a correct index: a username belongs to the flat index
//! if and only if it also appears in exactly one chunk and has a live
//! record. This file checks that property directly against raw contract
//! storage — not through `get_all_registered`, which silently drops any
//! index entry whose record is missing and so could never itself catch a
//! membership bug — across register / remove / compact sequences. See
//! `docs/REGISTRY_INVARIANTS.md#hole-policy`.

#![cfg(test)]

use soroban_sdk::{symbol_short, testutils::Address as _, Address, BytesN, Env, String, Vec};

use trustbridge_contract::{ContractError, ExportPage, TrustBridgeContract};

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

fn export_page(
    env: &Env,
    contract_id: &Address,
    cursor: Option<BytesN<8>>,
    limit: u32,
    public: bool,
) -> ExportPage {
    env.as_contract(contract_id, || {
        if public {
            TrustBridgeContract::get_public_paginated(env.clone(), cursor, limit).unwrap()
        } else {
            TrustBridgeContract::get_registered_paginated(env.clone(), cursor, limit).unwrap()
        }
    })
}

fn assert_exports_match(
    env: &Env,
    contract_id: &Address,
    reference_id: &Address,
    expected_names: &Vec<String>,
    limit: u32,
    public: bool,
) {
    let mut actual_cursor = None;
    let mut reference_cursor = None;
    let mut seen = 0;

    loop {
        let actual = export_page(env, contract_id, actual_cursor, limit, public);
        let reference = export_page(env, reference_id, reference_cursor, limit, public);

        assert_eq!(actual.total, expected_names.len());
        assert_eq!(actual.records, reference.records);
        assert_eq!(actual.merkle_root, reference.merkle_root);
        assert_eq!(actual.has_more, reference.has_more);
        assert_eq!(
            actual.next_cursor.is_some(),
            reference.next_cursor.is_some()
        );

        for i in 0..actual.records.len() {
            let (username, _) = actual.records.get(i).unwrap();
            assert_eq!(username, expected_names.get(seen).unwrap());
            seen += 1;
        }

        if !actual.has_more {
            break;
        }
        actual_cursor = actual.next_cursor;
        reference_cursor = reference.next_cursor;
    }

    assert_eq!(seen, expected_names.len());
}

/// Reads the flat index and every chunk directly out of instance/persistent
/// storage and asserts the membership property in both directions:
/// - every flat-index entry has a live record and appears in the chunks;
/// - every chunked entry appears in the flat index.
///
/// This does not assert anything about *how full* individual chunks are —
/// per the documented hole policy, a chunk shrinking below `CHUNK_SIZE`
/// after a removal is allowed and is not itself a violation. Only
/// membership (not chunk density) is a correctness property here.
fn assert_index_membership_property(env: &Env, contract_id: &Address) {
    env.as_contract(contract_id, || {
        let index: Vec<String> = env
            .storage()
            .instance()
            .get(&symbol_short!("idx"))
            .unwrap_or_else(|| Vec::new(env));

        let chunk_count: u32 = env
            .storage()
            .instance()
            .get(&symbol_short!("chkcnt")) // CHUNK_CNT_KEY — persisted as chkcnt, not chunkcnt
            .unwrap_or(0);

        let mut chunked: Vec<String> = Vec::new(env);
        for c in 0..chunk_count {
            let chunk: Vec<String> = env
                .storage()
                .persistent()
                .get(&(symbol_short!("chunk"), c))
                .unwrap_or_else(|| Vec::new(env));
            for u in chunk.iter() {
                chunked.push_back(u);
            }
        }

        assert_eq!(
            index.len(),
            chunked.len(),
            "flat index and the union of all chunks must have the same length"
        );

        for username in index.iter() {
            assert!(
                TrustBridgeContract::has_record(env.clone(), username.clone()),
                "flat index contains {:?} but it has no backing record",
                username
            );
            assert!(
                chunked.contains(username.clone()),
                "flat index contains {:?} but it is missing from every chunk",
                username
            );
        }

        for username in chunked.iter() {
            assert!(
                index.contains(username.clone()),
                "a chunk contains {:?} but it is missing from the flat index",
                username
            );
            assert!(
                TrustBridgeContract::has_record(env.clone(), username.clone()),
                "a chunk contains {:?} but it has no backing record",
                username
            );
        }
    });
}

#[test]
fn test_index_membership_property_holds_across_register_remove_compact_sequence() {
    let (env, admin, contract_id) = setup();

    let names = ["alice", "bob", "carol", "dave", "eve"];
    let mut addrs = Vec::new(&env);
    for _ in 0..names.len() {
        addrs.push_back(Address::generate(&env));
    }

    // Register all five.
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        for (i, name) in names.iter().enumerate() {
            TrustBridgeContract::register(
                env.clone(),
                s(&env, name),
                addrs.get(i as u32).unwrap(),
                Vec::new(&env),
            )
            .unwrap();
        }
    });
    assert_index_membership_property(&env, &contract_id);

    // Remove a middle entry — no compaction yet.
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::remove(env.clone(), admin.clone(), s(&env, "carol")).unwrap();
    });
    assert_index_membership_property(&env, &contract_id);

    // Remove the first entry too, then compact.
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::remove(env.clone(), admin.clone(), s(&env, "alice")).unwrap();
    });
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::compact_index(env.clone()).unwrap();
    });
    assert_index_membership_property(&env, &contract_id);

    // Remove down to a single survivor, compacting again.
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::remove(env.clone(), admin.clone(), s(&env, "bob")).unwrap();
    });
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::remove(env.clone(), admin.clone(), s(&env, "dave")).unwrap();
    });
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::compact_index(env.clone()).unwrap();
    });
    assert_index_membership_property(&env, &contract_id);

    // Remove the last remaining entry — empty-registry edge case.
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::remove(env.clone(), admin.clone(), s(&env, "eve")).unwrap();
    });
    assert_index_membership_property(&env, &contract_id);

    // Re-register into the now-empty registry to confirm the property holds
    // after a full empty -> non-empty cycle too.
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::register(
            env.clone(),
            s(&env, "frank"),
            Address::generate(&env),
            Vec::new(&env),
        )
        .unwrap();
    });
    assert_index_membership_property(&env, &contract_id);
}

#[test]
fn test_index_membership_property_holds_at_chunk_boundary() {
    let (env, admin, contract_id) = setup();

    // CHUNK_SIZE is 50 (docs/REGISTRY_INVARIANTS.md); register enough users
    // to span two chunks, then remove across the boundary and compact.
    let total = 60u32;
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        for i in 0..total {
            let name = format!("user{i}");
            TrustBridgeContract::register(
                env.clone(),
                s(&env, &name),
                Address::generate(&env),
                Vec::new(&env),
            )
            .unwrap();
        }
    });
    assert_index_membership_property(&env, &contract_id);

    // Remove a run of usernames straddling the chunk boundary (indices
    // 45..=54), then compact.
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        for i in 45..55 {
            let name = format!("user{i}");
            TrustBridgeContract::remove(env.clone(), admin.clone(), s(&env, &name)).unwrap();
        }
    });
    assert_index_membership_property(&env, &contract_id);

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::compact_index(env.clone()).unwrap();
    });
    assert_index_membership_property(&env, &contract_id);
}

#[test]
fn test_export_merkle_roots_remain_continuous_after_removals_and_compaction() {
    let (env, admin, contract_id) = setup();
    let reference_id = env.register(TrustBridgeContract, ());
    let names = 0..60u32;
    let removed = [2u32, 48, 49, 50, 51, 59];
    let mut addresses = Vec::new(&env);

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        for i in names.clone() {
            let address = Address::generate(&env);
            TrustBridgeContract::register(
                env.clone(),
                s(&env, &format!("user{i}")),
                address.clone(),
                Vec::new(&env),
            )
            .unwrap();
            addresses.push_back(address);
        }
    });

    let original_root = export_page(&env, &contract_id, None, 100, false).merkle_root;
    let stale_cursor = export_page(&env, &contract_id, None, 7, false)
        .next_cursor
        .unwrap();
    let mut expected_names = Vec::new(&env);
    for i in 0..60u32 {
        if !removed.contains(&i) {
            expected_names.push_back(s(&env, &format!("user{i}")));
        }
    }

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        for i in removed {
            let username = s(&env, &format!("user{i}"));
            TrustBridgeContract::remove(env.clone(), admin.clone(), username).unwrap();
        }
    });

    env.mock_all_auths();
    env.as_contract(&reference_id, || {
        TrustBridgeContract::initialize(env.clone(), admin.clone()).unwrap();
        for i in 0..60u32 {
            if !removed.contains(&i) {
                let username = s(&env, &format!("user{i}"));
                TrustBridgeContract::register(
                    env.clone(),
                    username,
                    addresses.get(i).unwrap(),
                    Vec::new(&env),
                )
                .unwrap();
            }
        }
    });

    assert_eq!(
        env.as_contract(&contract_id, || {
            TrustBridgeContract::get_registered_paginated(
                env.clone(),
                Some(stale_cursor),
                7,
            )
        }),
        Err(ContractError::InvalidCursor)
    );

    let post_removal_root = export_page(&env, &contract_id, None, 100, false).merkle_root;
    assert_ne!(
        original_root, post_removal_root,
        "removing records must produce a root for the changed live record set"
    );
    for public in [false, true] {
        assert_exports_match(&env, &contract_id, &reference_id, &expected_names, 7, public);
        assert_exports_match(
            &env,
            &contract_id,
            &reference_id,
            &expected_names,
            100,
            public,
        );
    }
    assert_index_membership_property(&env, &contract_id);

    let cursor_across_compaction = export_page(&env, &contract_id, None, 7, false)
        .next_cursor
        .unwrap();
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::compact_index(env.clone()).unwrap();
    });

    let reference_first = export_page(&env, &reference_id, None, 7, false);
    let expected_after_cursor = export_page(
        &env,
        &reference_id,
        reference_first.next_cursor,
        7,
        false,
    );
    let resumed_after_compaction = export_page(
        &env,
        &contract_id,
        Some(cursor_across_compaction),
        7,
        false,
    );
    assert_eq!(
        resumed_after_compaction.records,
        expected_after_cursor.records
    );
    assert_eq!(
        resumed_after_compaction.merkle_root,
        expected_after_cursor.merkle_root
    );

    for public in [false, true] {
        assert_exports_match(&env, &contract_id, &reference_id, &expected_names, 7, public);
        assert_exports_match(
            &env,
            &contract_id,
            &reference_id,
            &expected_names,
            100,
            public,
        );
    }
    assert_index_membership_property(&env, &contract_id);
}
