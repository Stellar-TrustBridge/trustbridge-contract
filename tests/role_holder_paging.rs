//! Contract-client coverage for `get_role_holder_count` and
//! `get_role_holders` paging (Issue #228 behaviour, pinned by Issue #1074).
//!
//! Documented semantics under test (see `src/lib.rs`, `src/storage.rs` and
//! `docs/DASHBOARD_SYNC.md#rbac-mirror-role-holders`):
//!
//! - `get_role_holder_count` is the length of the role enumeration index. It
//!   moves on grant and `remove_role`; a re-grant to an address already in the
//!   index does not add a second entry.
//! - Expiry is lazy: an expired grant stays in the index (and in the count)
//!   until `remove_role`, but `get_role_holders` skips it because it resolves
//!   roles through `get_role`. So with no expired grants the count equals the
//!   rows returned by paging to the end; with expired grants the count is
//!   larger by exactly the number of expired grants.
//! - `limit = 0` means "use the cap" (`MAX_ROLE_PAGE_LIMIT`, 50); a larger
//!   limit is clamped to the cap; an `offset` at or past the end returns an
//!   empty page, never an error.
//!
//! Run with `cargo test --test role_holder_paging`.

#![cfg(test)]

use soroban_sdk::{
    testutils::{Address as _, Ledger as _, MockAuth, MockAuthInvoke},
    Address, Env, IntoVal,
};
use trustbridge_contract::{
    ContractError, Role, RoleHolder, TrustBridgeContract, TrustBridgeContractClient,
};

/// Mirrors `MAX_ROLE_PAGE_LIMIT` in `src/storage.rs` (not exported).
const ROLE_PAGE_CAP: u32 = 50;
const NOW: u64 = 1_000;

fn setup() -> (Env, TrustBridgeContractClient<'static>, Address) {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().set_timestamp(NOW);
    let client = TrustBridgeContractClient::new(&env, &env.register(TrustBridgeContract, ()));
    let admin = Address::generate(&env);
    client.initialize(&admin);
    (env, client, admin)
}

/// Walks `get_role_holders` from offset 0 to the end with `page_size`.
fn page_all(client: &TrustBridgeContractClient, page_size: u32) -> std::vec::Vec<RoleHolder> {
    let mut out = std::vec::Vec::new();
    let mut offset = 0u32;
    // The index length bounds the walk; the page may be short when entries
    // are skipped (expired), so advance by the requested window, not by rows.
    let window = if page_size == 0 || page_size > ROLE_PAGE_CAP {
        ROLE_PAGE_CAP
    } else {
        page_size
    };
    let total = client.get_role_holder_count();
    while offset < total {
        for holder in client.get_role_holders(&offset, &page_size).iter() {
            out.push(holder);
        }
        offset += window;
    }
    out
}

// ── Count across the role lifecycle ─────────────────────────────────────────

/// Happy path: the admin is counted after `initialize`, and the count follows
/// grant, revoke and re-grant.
#[test]
fn count_tracks_grant_revoke_and_regrant() {
    let (env, client, admin) = setup();
    assert_eq!(client.get_role_holder_count(), 1, "admin is a holder");
    assert_eq!(
        page_all(&client, 0),
        std::vec![RoleHolder {
            address: admin.clone(),
            role: Role::Admin
        }]
    );

    let verifier = Address::generate(&env);
    client.set_role(&verifier, &Role::Verifier);
    assert_eq!(client.get_role_holder_count(), 2);

    // Re-granting (even a different role) does not add a second index entry.
    client.set_role(&verifier, &Role::Revoker);
    assert_eq!(client.get_role_holder_count(), 2);

    client.remove_role(&verifier);
    assert_eq!(client.get_role_holder_count(), 1);

    // Idempotent revoke: nothing more to remove.
    client.remove_role(&verifier);
    assert_eq!(client.get_role_holder_count(), 1);

    client.set_role(&verifier, &Role::Verifier);
    assert_eq!(client.get_role_holder_count(), 2);
    assert_eq!(page_all(&client, 0).len() as u32, 2);
}

/// Expired grants stay in the count until `remove_role`, but are skipped by
/// `get_role_holders`. A re-grant brings the row back without a new index
/// entry.
#[test]
fn expired_grant_counted_but_not_listed_until_removed_or_regranted() {
    let (env, client, admin) = setup();
    let contractor = Address::generate(&env);
    client.set_role_with_expiry(&contractor, &Role::Verifier, &Some(NOW + 100));
    assert_eq!(client.get_role_holder_count(), 2);
    assert_eq!(page_all(&client, 0).len(), 2);

    // Expiry is inclusive.
    env.ledger().set_timestamp(NOW + 100);
    assert_eq!(client.get_role(&contractor), None);
    assert_eq!(client.get_role_holder_count(), 2, "lazy expiry keeps the index entry");
    let rows = page_all(&client, 0);
    assert_eq!(
        rows,
        std::vec![RoleHolder {
            address: admin.clone(),
            role: Role::Admin
        }],
        "expired holder is skipped by get_role_holders"
    );
    assert_eq!(client.get_role_holder_count() - rows.len() as u32, 1);

    // Re-grant: same index slot, row is listed again.
    client.set_role(&contractor, &Role::Verifier);
    assert_eq!(client.get_role_holder_count(), 2);
    assert_eq!(page_all(&client, 0).len(), 2);

    // Let it lapse again, then remove: count and rows agree once more.
    client.set_role_with_expiry(&contractor, &Role::Verifier, &Some(NOW + 200));
    env.ledger().set_timestamp(NOW + 200);
    assert_eq!(client.get_role_holder_count(), 2);
    client.remove_role(&contractor);
    assert_eq!(client.get_role_holder_count(), 1);
    assert_eq!(page_all(&client, 0).len(), 1);
}

// ── Paging ──────────────────────────────────────────────────────────────────

/// With no expired grants, count equals the rows returned by paging to the
/// end, for several page sizes, in grant order with no duplicates.
#[test]
fn count_equals_rows_when_paging_to_the_end() {
    let (env, client, admin) = setup();
    let mut expected = std::vec![admin.clone()];
    for _ in 0..(ROLE_PAGE_CAP + 4) {
        let a = Address::generate(&env);
        client.set_role(&a, &Role::Verifier);
        expected.push(a);
    }
    let count = client.get_role_holder_count();
    assert_eq!(count, ROLE_PAGE_CAP + 5);

    for page_size in [0u32, 1, 7, ROLE_PAGE_CAP, ROLE_PAGE_CAP + 10] {
        let rows = page_all(&client, page_size);
        assert_eq!(rows.len() as u32, count, "page_size {page_size}");
        let addrs: std::vec::Vec<Address> = rows.into_iter().map(|h| h.address).collect();
        assert_eq!(addrs, expected, "page_size {page_size}: grant order");
    }
}

/// `limit = 0` means the cap, and a limit above the cap is clamped.
#[test]
fn limit_zero_and_oversized_limit_use_the_cap() {
    let (env, client, _admin) = setup();
    for _ in 0..(ROLE_PAGE_CAP + 4) {
        client.set_role(&Address::generate(&env), &Role::Verifier);
    }

    assert_eq!(client.get_role_holders(&0, &0).len(), ROLE_PAGE_CAP);
    assert_eq!(client.get_role_holders(&0, &(ROLE_PAGE_CAP + 1)).len(), ROLE_PAGE_CAP);
    assert_eq!(client.get_role_holders(&0, &u32::MAX).len(), ROLE_PAGE_CAP);
    // The tail page after the cap holds the remainder.
    assert_eq!(client.get_role_holders(&ROLE_PAGE_CAP, &0).len(), 5);
    assert_eq!(client.get_role_holders(&0, &3).len(), 3);
}

/// Edge: an offset at or past the end returns an empty page, not an error.
#[test]
fn offset_past_end_returns_empty_page() {
    let (env, client, _admin) = setup();
    client.set_role(&Address::generate(&env), &Role::Verifier);
    let count = client.get_role_holder_count();

    assert_eq!(client.get_role_holders(&count, &0).len(), 0);
    assert_eq!(client.get_role_holders(&(count + 1), &10).len(), 0);
    assert_eq!(client.get_role_holders(&u32::MAX, &u32::MAX).len(), 0);
    assert!(client.try_get_role_holders(&u32::MAX, &0).is_ok());
}

// ── Failure paths leave count and listing untouched ─────────────────────────

/// Failure path 1 — a non-admin grant is refused and the count does not move.
#[test]
fn non_admin_grant_is_refused_and_count_unchanged() {
    let (env, client, _admin) = setup();
    let before = client.get_role_holder_count();

    let intruder = Address::generate(&env);
    let target = Address::generate(&env);
    env.mock_auths(&[MockAuth {
        address: &intruder,
        invoke: &MockAuthInvoke {
            contract: &client.address,
            fn_name: "set_role",
            args: (target.clone(), Role::Verifier).into_val(&env),
            sub_invokes: &[],
        },
    }]);
    assert!(client.try_set_role(&target, &Role::Verifier).is_err());
    assert_eq!(client.get_role_holder_count(), before);
    assert_eq!(page_all(&client, 0).len() as u32, before);
}

/// Failure path 2 — grants and revokes while paused return `Paused` and
/// neither the count nor the listing changes.
#[test]
fn paused_grant_and_revoke_are_refused_and_count_unchanged() {
    let (env, client, _admin) = setup();
    let holder = Address::generate(&env);
    client.set_role(&holder, &Role::Verifier);
    client.pause(&1);
    let before = client.get_role_holder_count();
    assert_eq!(before, 2);

    assert_eq!(
        client.try_set_role(&Address::generate(&env), &Role::Verifier),
        Err(Ok(ContractError::Paused))
    );
    assert_eq!(client.try_remove_role(&holder), Err(Ok(ContractError::Paused)));
    // Reads keep working while paused.
    assert_eq!(client.get_role_holder_count(), before);
    assert_eq!(page_all(&client, 0).len() as u32, before);
}

/// Uninitialized instance: both reads answer with an empty view.
#[test]
fn uninitialized_instance_has_no_holders() {
    let env = Env::default();
    let client = TrustBridgeContractClient::new(&env, &env.register(TrustBridgeContract, ()));
    assert_eq!(client.get_role_holder_count(), 0);
    assert_eq!(client.get_role_holders(&0, &0).len(), 0);
}
