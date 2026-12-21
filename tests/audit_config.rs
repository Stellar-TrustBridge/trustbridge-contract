//! Contract-client tests for `get_audit_config` / `set_audit_config`
//! (Issue #1084).
//!
//! Every call goes through the generated `TrustBridgeContractClient`, so these
//! tests exercise the real entry-point ABI (argument decoding, auth, error
//! mapping, events) rather than the storage helpers.
//!
//! Covers:
//! - defaults returned before any configuration is written
//! - admin-only update (happy path, non-admin caller, uninitialized contract)
//! - `max_events` bounds: 0, 1, `MAX_AUDIT_LOG_ENTRIES`, and over the max
//! - the `AuditConfigChangedEvent` payload and topics
//! - lowering `max_events` rotates the audit log (oldest entries evicted)
//!
//! Run locally with:
//!
//! ```text
//! cargo test --test audit_config
//! make test-audit-config
//! ```

#![cfg(test)]

use soroban_sdk::{
    testutils::{Address as _, Events as _, Ledger as _},
    Address, Env, Event as _, String, Vec,
};

use trustbridge_contract::{
    AuditConfig, AuditConfigChangedEvent, AuditEventType, ContractError,
    TrustBridgeContract, TrustBridgeContractClient, MAX_AUDIT_LOG_ENTRIES,
};

fn setup() -> (Env, TrustBridgeContractClient<'static>, Address, Address) {
    let env = Env::default();
    let admin = Address::generate(&env);
    let contract_id = env.register(TrustBridgeContract, ());
    let client = TrustBridgeContractClient::new(&env, &contract_id);
    env.mock_all_auths();
    client.initialize(&admin);
    (env, client, admin, contract_id)
}

fn s(env: &Env, text: &str) -> String {
    String::from_str(env, text)
}

/// Register `n` contributors, each of which appends one audit entry.
fn register_n(env: &Env, client: &TrustBridgeContractClient, prefix: &str, n: u32) {
    for i in 0..n {
        let name = format!("{prefix}{i}");
        client.register(&s(env, &name), &Address::generate(env), &Vec::new(env));
    }
}

// ── Defaults ──────────────────────────────────────────────────────────────────

#[test]
fn get_audit_config_returns_defaults_before_configuration() {
    let (_env, client, _admin, _contract_id) = setup();

    let config = client.get_audit_config();
    assert_eq!(config, AuditConfig::default());
    assert!(config.enabled, "auditing is on by default");
    assert_eq!(config.max_events, 1000, "documented default max_events");
    assert!(config.log_unauthorized, "unauthorized attempts logged by default");
}

#[test]
fn get_audit_config_is_readable_without_initialize() {
    let env = Env::default();
    let contract_id = env.register(TrustBridgeContract, ());
    let client = TrustBridgeContractClient::new(&env, &contract_id);

    // Read-only and unauthenticated: falls back to the default config.
    assert_eq!(client.get_audit_config(), AuditConfig::default());
}

// ── Admin-only update ─────────────────────────────────────────────────────────

#[test]
fn set_audit_config_by_admin_persists_and_requires_admin_auth() {
    let (env, client, admin, _contract_id) = setup();

    client.set_audit_config(&admin, &false, &42, &false);

    // The admin's signature was what authorized the change.
    let auths = env.auths();
    assert_eq!(auths.len(), 1, "exactly one authorization requested");
    assert_eq!(auths[0].0, admin, "set_audit_config must require admin auth");

    assert_eq!(
        client.get_audit_config(),
        AuditConfig::custom(false, 42, false)
    );

    // Repeating the same call is idempotent for the stored config.
    client.set_audit_config(&admin, &false, &42, &false);
    assert_eq!(
        client.get_audit_config(),
        AuditConfig::custom(false, 42, false)
    );
}

#[test]
fn set_audit_config_rejects_non_admin_and_preserves_config() {
    let (env, client, admin, _contract_id) = setup();
    let intruder = Address::generate(&env);

    client.set_audit_config(&admin, &true, &50, &true);
    let before = client.get_audit_config();
    let attempts_before = client.get_audit_stats().unauthorized_attempts;

    assert_eq!(
        client.try_set_audit_config(&intruder, &false, &1, &false),
        Err(Ok(ContractError::NotAuthorized))
    );

    assert_eq!(
        client.get_audit_config(),
        before,
        "a non-admin must not change the audit config"
    );

    // The rejected attempt is itself audited under the *current* config.
    assert_eq!(
        client.get_audit_stats().unauthorized_attempts,
        attempts_before + 1
    );
    let logs = client.get_audit_logs();
    let last = logs.last().expect("an UnauthorizedAttempt entry");
    assert_eq!(last.event_type, AuditEventType::UnauthorizedAttempt);
    assert_eq!(last.actor, Some(intruder));
    assert_eq!(last.details, Some(s(&env, "set_audit_config")));
}

#[test]
fn set_audit_config_before_initialize_fails_with_not_initialized() {
    let env = Env::default();
    let contract_id = env.register(TrustBridgeContract, ());
    let client = TrustBridgeContractClient::new(&env, &contract_id);
    let caller = Address::generate(&env);
    env.mock_all_auths();

    assert_eq!(
        client.try_set_audit_config(&caller, &true, &10, &true),
        Err(Ok(ContractError::NotInitialized))
    );
    assert_eq!(client.get_audit_config(), AuditConfig::default());
}

// ── max_events bounds ─────────────────────────────────────────────────────────
//
// `max_events` is stored exactly as given; the ring-buffer capacity applied on
// each write is `max_events.clamp(1, MAX_AUDIT_LOG_ENTRIES)`.

#[test]
fn max_events_zero_is_stored_and_behaves_as_one() {
    let (env, client, admin, _contract_id) = setup();
    register_n(&env, &client, "zero", 3);

    client.set_audit_config(&admin, &true, &0, &true);
    assert_eq!(client.get_audit_config().max_events, 0);

    // 0 never disables retention: the ring keeps exactly the newest entry.
    let logs = client.get_audit_logs();
    assert_eq!(logs.len(), 1);
    assert_eq!(
        logs.get(0).unwrap().event_type,
        AuditEventType::AuditConfigChanged
    );

    register_n(&env, &client, "zeroafter", 2);
    let logs = client.get_audit_logs();
    assert_eq!(logs.len(), 1);
    assert_eq!(
        logs.get(0).unwrap().event_type,
        AuditEventType::UserRegistered
    );
}

#[test]
fn max_events_one_keeps_only_newest_entry() {
    let (env, client, admin, _contract_id) = setup();
    register_n(&env, &client, "one", 3);

    client.set_audit_config(&admin, &true, &1, &true);
    assert_eq!(client.get_audit_config().max_events, 1);
    assert_eq!(client.get_audit_logs().len(), 1);

    register_n(&env, &client, "oneafter", 3);
    assert_eq!(client.get_audit_logs().len(), 1);
}

#[test]
fn max_events_at_max_is_accepted() {
    let (env, client, admin, _contract_id) = setup();

    client.set_audit_config(&admin, &true, &MAX_AUDIT_LOG_ENTRIES, &true);
    assert_eq!(client.get_audit_config().max_events, MAX_AUDIT_LOG_ENTRIES);

    register_n(&env, &client, "max", 3);
    let logs = client.get_audit_logs();
    assert!(logs.len() <= MAX_AUDIT_LOG_ENTRIES);
    assert_eq!(
        logs.last().unwrap().event_type,
        AuditEventType::UserRegistered
    );
}

#[test]
fn max_events_over_max_is_stored_but_capped_at_max() {
    let env = Env::default();
    // Filling the whole ring in one test is far beyond one transaction's
    // budget; real traffic spreads these writes across many transactions.
    env.cost_estimate().budget().reset_unlimited();
    env.cost_estimate().disable_resource_limits();
    let admin = Address::generate(&env);
    let contract_id = env.register(TrustBridgeContract, ());
    let client = TrustBridgeContractClient::new(&env, &contract_id);
    env.mock_all_auths();
    client.initialize(&admin);

    let over = MAX_AUDIT_LOG_ENTRIES + 1;
    client.set_audit_config(&admin, &true, &over, &true);
    assert_eq!(
        client.get_audit_config().max_events,
        over,
        "the requested value is stored verbatim"
    );

    register_n(&env, &client, "over", MAX_AUDIT_LOG_ENTRIES + 5);
    assert_eq!(
        client.get_audit_logs().len(),
        MAX_AUDIT_LOG_ENTRIES,
        "retention never exceeds MAX_AUDIT_LOG_ENTRIES"
    );

    client.set_audit_config(&admin, &true, &u32::MAX, &true);
    assert_eq!(client.get_audit_config().max_events, u32::MAX);
    assert_eq!(client.get_audit_logs().len(), MAX_AUDIT_LOG_ENTRIES);
}

// ── Event payload ─────────────────────────────────────────────────────────────

#[test]
fn set_audit_config_emits_audit_config_changed_event() {
    let (env, client, admin, contract_id) = setup();
    env.ledger().set_timestamp(1_700_000_000);

    client.set_audit_config(&admin, &false, &7, &true);

    let expected = AuditConfigChangedEvent {
        admin: admin.clone(),
        enabled: false,
        max_events: 7,
        log_unauthorized: true,
        timestamp: 1_700_000_000,
    };
    assert_eq!(
        env.events().all(),
        soroban_sdk::vec![
            &env,
            (
                contract_id.clone(),
                expected.topics(&env),
                expected.data(&env),
            )
        ],
        "AuditConfigChangedEvent payload or topics changed"
    );

    // The change is recorded in the audit log even though it disabled auditing.
    let logs = client.get_audit_logs();
    let last = logs.last().unwrap();
    assert_eq!(last.event_type, AuditEventType::AuditConfigChanged);
    assert_eq!(last.actor, Some(admin));
    assert_eq!(last.timestamp, 1_700_000_000);
}

#[test]
fn rejected_set_audit_config_emits_no_config_event() {
    let (env, client, _admin, contract_id) = setup();
    let intruder = Address::generate(&env);

    assert_eq!(
        client.try_set_audit_config(&intruder, &false, &1, &false),
        Err(Ok(ContractError::NotAuthorized))
    );

    let filtered = env.events().all().filter_by_contract(&contract_id);
    assert!(
        filtered.events().is_empty(),
        "a rejected call must not publish AuditConfigChangedEvent"
    );
}

// ── Rotation on lowered max_events ────────────────────────────────────────────

#[test]
fn lowering_max_events_rotates_log_oldest_first() {
    let (env, client, admin, _contract_id) = setup();
    register_n(&env, &client, "rot", 6);

    let before = client.get_audit_logs();
    assert!(before.len() >= 6);

    // Lowering to 3 trims on the AuditConfigChanged entry that the same call
    // writes: the two newest pre-existing entries survive, plus the change.
    client.set_audit_config(&admin, &true, &3, &true);
    let after = client.get_audit_logs();
    assert_eq!(after.len(), 3);
    assert_eq!(after.get(0).unwrap(), before.get(before.len() - 2).unwrap());
    assert_eq!(after.get(1).unwrap(), before.get(before.len() - 1).unwrap());
    assert_eq!(
        after.get(2).unwrap().event_type,
        AuditEventType::AuditConfigChanged
    );

    // Further writes keep rotating at the new capacity (FIFO eviction).
    register_n(&env, &client, "rotafter", 2);
    let rotated = client.get_audit_logs();
    assert_eq!(rotated.len(), 3);
    assert_eq!(
        rotated.get(0).unwrap().event_type,
        AuditEventType::AuditConfigChanged
    );
    assert_eq!(
        rotated.get(2).unwrap().event_type,
        AuditEventType::UserRegistered
    );

    // Stats are cumulative and are not reset by rotation.
    let stats = client.get_audit_stats();
    assert!(stats.total_events >= before.len() + 3);
}
