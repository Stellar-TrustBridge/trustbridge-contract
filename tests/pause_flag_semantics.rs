//! Pins `is_contract_paused` versus `is_emergency_paused` semantics
//! (Issue #1075).
//!
//! The contract has two independent pause flags:
//!
//! - the **normal** pause (`PAUSED_KEY`), set by `pause` / `unpause`, read by
//!   `is_paused` and its indexer alias `is_contract_paused`;
//! - the **emergency** pause (`EMERGENCY_PAUSE_KEY`), set by
//!   `emergency_pause` / `clear_emergency_pause`, read by
//!   `is_emergency_paused`, with its activation time in
//!   `emergency_pause_timestamp`.
//!
//! `is_contract_paused` reports the normal flag **only** — it is `false`
//! during an emergency-only pause. Writes are blocked when **either** flag is
//! set (`require_not_paused`). The truth table is documented in
//! `docs/ADMIN_RUNBOOK.md#pause-flag-truth-table-issue-1075`.
//!
//! Every call goes through the generated contract client.
//!
//! Run with `cargo test --test pause_flag_semantics`.

#![cfg(test)]

use soroban_sdk::{
    testutils::{Address as _, Ledger as _, MockAuth, MockAuthInvoke},
    Address, Env, IntoVal, String, Vec,
};
use trustbridge_contract::{ContractError, TrustBridgeContract, TrustBridgeContractClient};

const NOW: u64 = 1_700_000_000;
/// `PauseReason::Maintenance`.
const REASON_MAINTENANCE: u32 = 1;
/// `PauseReason::Unpause`.
const REASON_UNPAUSE: u32 = 4;

struct Fixture {
    env: Env,
    client: TrustBridgeContractClient<'static>,
    admin: Address,
}

fn setup() -> Fixture {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().set_timestamp(NOW);
    let client = TrustBridgeContractClient::new(&env, &env.register(TrustBridgeContract, ()));
    let admin = Address::generate(&env);
    client.initialize(&admin);
    Fixture { env, client, admin }
}

/// One row of the truth table.
struct Row {
    name: &'static str,
    normal: bool,
    emergency: bool,
}

const STATES: [Row; 4] = [
    Row {
        name: "neither",
        normal: false,
        emergency: false,
    },
    Row {
        name: "normal pause",
        normal: true,
        emergency: false,
    },
    Row {
        name: "emergency pause",
        normal: false,
        emergency: true,
    },
    Row {
        name: "both",
        normal: true,
        emergency: true,
    },
];

fn enter(f: &Fixture, normal: bool, emergency: bool) {
    if normal {
        f.client.pause(&REASON_MAINTENANCE);
    }
    if emergency {
        f.client.emergency_pause(&f.admin);
    }
}

fn try_write(f: &Fixture) -> bool {
    f.client
        .try_register(
            &String::from_str(&f.env, "octocat"),
            &Address::generate(&f.env),
            &Vec::new(&f.env),
        )
        .is_ok()
}

/// Asserts every pause read against the expected flags.
fn assert_flags(f: &Fixture, label: &str, normal: bool, emergency: bool, ts: u64) {
    assert_eq!(f.client.is_contract_paused(), normal, "{label}: is_contract_paused");
    assert_eq!(f.client.is_paused(), normal, "{label}: is_paused");
    assert_eq!(f.client.is_emergency_paused(), emergency, "{label}: is_emergency_paused");
    assert_eq!(f.client.emergency_pause_timestamp(), ts, "{label}: emergency_pause_timestamp");
    let probes = f.client.get_health_probes();
    assert_eq!(probes.emergency_paused, emergency, "{label}: probes.emergency_paused");
    assert_eq!(probes.emergency_pause_ts, ts, "{label}: probes.emergency_pause_ts");
}

// ── Truth table ─────────────────────────────────────────────────────────────

/// Happy path: each of the four states reports exactly its own flags, and
/// writes are blocked iff either flag is set.
#[test]
fn truth_table_across_four_states() {
    for row in STATES.iter() {
        let f = setup();
        enter(&f, row.normal, row.emergency);

        let ts = if row.emergency { NOW } else { 0 };
        assert_flags(&f, row.name, row.normal, row.emergency, ts);

        let blocked = row.normal || row.emergency;
        if blocked {
            assert_eq!(
                f.client.try_register(
                    &String::from_str(&f.env, "octocat"),
                    &Address::generate(&f.env),
                    &Vec::new(&f.env),
                ),
                Err(Ok(ContractError::Paused)),
                "{}: writes must be blocked",
                row.name
            );
        } else {
            assert!(try_write(&f), "{}: writes must succeed", row.name);
        }
    }
}

// ── Clearing one pause never clears the other ───────────────────────────────

/// From "both": `unpause` clears only the normal flag; the emergency flag and
/// its timestamp stay, and writes stay blocked.
#[test]
fn unpause_does_not_clear_emergency_pause() {
    let f = setup();
    enter(&f, true, true);

    f.env.ledger().set_timestamp(NOW + 60);
    f.client.unpause(&REASON_UNPAUSE);
    assert_flags(&f, "after unpause", false, true, NOW);
    assert!(!try_write(&f), "emergency pause still blocks writes");

    f.client.clear_emergency_pause();
    assert_flags(&f, "after both cleared", false, false, NOW);
    assert!(try_write(&f));
}

/// From "both": `clear_emergency_pause` clears only the emergency flag; the
/// normal pause stays and writes stay blocked.
#[test]
fn clear_emergency_pause_does_not_clear_normal_pause() {
    let f = setup();
    enter(&f, true, true);

    f.env.ledger().set_timestamp(NOW + 60);
    f.client.clear_emergency_pause();
    assert_flags(&f, "after clear_emergency_pause", true, false, NOW);
    assert!(!try_write(&f), "normal pause still blocks writes");

    f.client.unpause(&REASON_UNPAUSE);
    assert_flags(&f, "after both cleared", false, false, NOW);
    assert!(try_write(&f));
}

/// Clearing the flag that is *not* set is a no-op for the one that is.
#[test]
fn clearing_the_unset_flag_leaves_the_set_one() {
    // Normal only: clear_emergency_pause is an idempotent no-op.
    let f = setup();
    enter(&f, true, false);
    f.client.clear_emergency_pause();
    assert_flags(&f, "normal + clear_emergency", true, false, 0);

    // Emergency only: unpause writes the normal flag false but leaves the
    // emergency flag untouched.
    let f = setup();
    enter(&f, false, true);
    f.client.unpause(&REASON_UNPAUSE);
    assert_flags(&f, "emergency + unpause", false, true, NOW);
}

// ── Failure paths leave both flags untouched ────────────────────────────────

/// Failure path 1 — an invalid pause reason is rejected and neither flag moves.
#[test]
fn invalid_pause_reason_changes_no_flag() {
    let f = setup();
    assert_eq!(f.client.try_pause(&5), Err(Ok(ContractError::InvalidPauseReason)));
    assert_flags(&f, "invalid pause", false, false, 0);

    enter(&f, true, true);
    assert_eq!(f.client.try_unpause(&5), Err(Ok(ContractError::InvalidPauseReason)));
    assert_flags(&f, "invalid unpause", true, true, NOW);
}

/// Failure path 2 — the guardian may trip the emergency pause but cannot
/// clear it, and cannot lift the normal pause either.
#[test]
fn guardian_cannot_clear_either_flag() {
    let f = setup();
    let guardian = Address::generate(&f.env);
    f.client.set_guardian(&guardian);
    f.client.pause(&REASON_MAINTENANCE);
    f.client.emergency_pause(&guardian);
    assert_flags(&f, "both via guardian", true, true, NOW);

    f.env.mock_auths(&[MockAuth {
        address: &guardian,
        invoke: &MockAuthInvoke {
            contract: &f.client.address,
            fn_name: "clear_emergency_pause",
            args: ().into_val(&f.env),
            sub_invokes: &[],
        },
    }]);
    assert!(f.client.try_clear_emergency_pause().is_err());

    f.env.mock_auths(&[MockAuth {
        address: &guardian,
        invoke: &MockAuthInvoke {
            contract: &f.client.address,
            fn_name: "unpause",
            args: (REASON_UNPAUSE,).into_val(&f.env),
            sub_invokes: &[],
        },
    }]);
    assert!(f.client.try_unpause(&REASON_UNPAUSE).is_err());

    assert_flags(&f, "after guardian attempts", true, true, NOW);
}

/// Failure path 3 — an unauthorized caller cannot trip the emergency pause;
/// `is_contract_paused` is unaffected either way.
#[test]
fn unauthorized_emergency_pause_changes_no_flag() {
    let f = setup();
    let intruder = Address::generate(&f.env);
    assert_eq!(f.client.try_emergency_pause(&intruder), Err(Ok(ContractError::NotAuthorized)));
    assert_flags(&f, "after intruder", false, false, 0);
}

/// Uninitialized instance: every read answers `false` / `0` without error.
#[test]
fn uninitialized_instance_reports_unpaused() {
    let env = Env::default();
    let client = TrustBridgeContractClient::new(&env, &env.register(TrustBridgeContract, ()));
    assert!(!client.is_contract_paused());
    assert!(!client.is_paused());
    assert!(!client.is_emergency_paused());
    assert_eq!(client.emergency_pause_timestamp(), 0);
}
