//! Audit regressions for privileged attestation-gate changes.

#![cfg(test)]

use soroban_sdk::testutils::Address as _;
use soroban_sdk::{Address, Env, String};

use trustbridge_contract::{
    AuditEventType, ContractError, TrustBridgeContract,
};

fn setup() -> (Env, Address, Address, Address) {
    let env = Env::default();
    let admin = Address::generate(&env);
    let upgrader = Address::generate(&env);
    let contract_id = env.register(TrustBridgeContract, ());

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::initialize(env.clone(), admin.clone()).unwrap();
    });

    (env, admin, upgrader, contract_id)
}

fn has_attempt(env: &Env, actor: &Address, operation: &str) -> bool {
    let details = String::from_str(env, operation);
    let logs = TrustBridgeContract::get_audit_logs(env.clone());

    for i in 0..logs.len() {
        let entry = logs.get(i).unwrap();
        if entry.event_type == AuditEventType::UnauthorizedAttempt
            && entry.actor == Some(actor.clone())
            && entry.details == Some(details.clone())
        {
            return true;
        }
    }
    false
}

#[test]
fn unauthorized_set_attestation_required_records_attempt_and_preserves_gate() {
    let (env, admin, upgrader, contract_id) = setup();

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::set_attestation_required(env.clone(), admin.clone(), true).unwrap();
    });

    let attempts_before =
        env.as_contract(&contract_id, || {
            TrustBridgeContract::get_audit_stats(env.clone()).unauthorized_attempts
        });

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::set_attestation_required(
                env.clone(),
                upgrader.clone(),
                false,
            ),
            Err(ContractError::NotAuthorized)
        );
    });

    env.as_contract(&contract_id, || {
        assert!(
            TrustBridgeContract::get_attestation_required(env.clone()),
            "unauthorized caller must not disable the attestation gate"
        );
        assert!(has_attempt(&env, &upgrader, "set_attestation_required"));

        let attempts_after =
            TrustBridgeContract::get_audit_stats(env.clone()).unauthorized_attempts;
        assert_eq!(
            attempts_after,
            attempts_before + 1,
            "one unauthorized gate-change attempt must increment the counter"
        );
    });
}

#[test]
fn unauthorized_set_attestation_required_is_suppressed_by_audit_config() {
    let (env, admin, upgrader, contract_id) = setup();

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::set_audit_config(
            env.clone(),
            admin.clone(),
            true,
            100,
            false,
        )
        .unwrap();
    });

    let attempts_before =
        env.as_contract(&contract_id, || {
            TrustBridgeContract::get_audit_stats(env.clone()).unauthorized_attempts
        });
    let logs_before =
        env.as_contract(&contract_id, || TrustBridgeContract::get_audit_logs(env.clone()));

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::set_attestation_required(env.clone(), upgrader.clone(), true),
            Err(ContractError::NotAuthorized)
        );
    });

    env.as_contract(&contract_id, || {
        assert!(!has_attempt(&env, &upgrader, "set_attestation_required"));
        assert_eq!(
            TrustBridgeContract::get_audit_logs(env.clone()).len(),
            logs_before.len()
        );
        assert_eq!(
            TrustBridgeContract::get_audit_stats(env.clone()).unauthorized_attempts,
            attempts_before
        );
        assert!(!TrustBridgeContract::get_attestation_required(env.clone()));
    });
}
