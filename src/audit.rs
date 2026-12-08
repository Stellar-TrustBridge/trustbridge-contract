/// Audit logging for tracking contract operations and admin actions.
///
/// This module provides structured audit events for compliance and debugging,
/// including admin actions, registrations, and verification events.
use soroban_sdk::{contracttype, Address, String};

/// Types of audit events that can be recorded.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[contracttype]
#[repr(u32)]
pub enum AuditEventType {
    // Codes are append-only for the same reason `ContractError`'s are: an
    // indexer stores the number, so renumbering silently re-labels history it
    // has already written. Add new variants at the end.
    /// Contract initialization
    ContractInitialized = 1,
    /// User registration
    UserRegistered = 2,
    /// User removal (self or admin)
    UserRemoved = 3,
    /// User verification
    UserVerified = 4,
    /// Admin action
    AdminAction = 5,
    /// Unauthorized access attempt
    UnauthorizedAttempt = 6,
    /// Data export (for dashboard sync)
    DataExported = 7,
    /// A verification was revoked (Issue #397).
    VerificationRevoked = 8,
    /// A registration was moved to a new username (Issue #397).
    UserRenamed = 9,
    /// The contract was paused, by `pause`, `set_paused` or `emergency_pause`.
    ContractPaused = 10,
    /// The contract was unpaused.
    ContractUnpaused = 11,
    /// A role was granted, activated, or changed.
    RoleChanged = 12,
    /// The contract WASM was replaced.
    ContractUpgraded = 13,
    /// The audit configuration was mutated (Issue #412).
    AuditConfigChanged = 14,
}

impl AuditEventType {
    /// Get a string representation of the event type.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            AuditEventType::ContractInitialized => "CONTRACT_INITIALIZED",
            AuditEventType::UserRegistered => "USER_REGISTERED",
            AuditEventType::UserRemoved => "USER_REMOVED",
            AuditEventType::UserVerified => "USER_VERIFIED",
            AuditEventType::AdminAction => "ADMIN_ACTION",
            AuditEventType::UnauthorizedAttempt => "UNAUTHORIZED_ATTEMPT",
            AuditEventType::DataExported => "DATA_EXPORTED",
            AuditEventType::VerificationRevoked => "VERIFICATION_REVOKED",
            AuditEventType::UserRenamed => "USER_RENAMED",
            AuditEventType::ContractPaused => "CONTRACT_PAUSED",
            AuditEventType::ContractUnpaused => "CONTRACT_UNPAUSED",
            AuditEventType::RoleChanged => "ROLE_CHANGED",
            AuditEventType::ContractUpgraded => "CONTRACT_UPGRADED",
            AuditEventType::AuditConfigChanged => "AUDIT_CONFIG_CHANGED",
        }
    }
}

/// Structured audit log entry.
#[derive(Clone, Debug, Eq, PartialEq)]
#[contracttype]
pub struct AuditLogEntry {
    pub event_type: AuditEventType,
    pub timestamp: u64,
    pub actor: Option<Address>,
    pub target_username: Option<String>,
    pub target_address: Option<Address>,
    pub details: Option<String>,
}

impl AuditLogEntry {
    /// Create a new audit log entry.
    #[must_use]
    pub fn new(event_type: AuditEventType, timestamp: u64, actor: Option<Address>) -> Self {
        AuditLogEntry {
            event_type,
            timestamp,
            actor,
            target_username: None,
            target_address: None,
            details: None,
        }
    }

    /// Add target username to the entry.
    #[must_use]
    pub fn with_username(mut self, username: String) -> Self {
        self.target_username = Some(username);
        self
    }

    /// Add target address to the entry.
    #[must_use]
    pub fn with_address(mut self, address: Address) -> Self {
        self.target_address = Some(address);
        self
    }

    /// Add details to the entry.
    #[must_use]
    pub fn with_details(mut self, details: String) -> Self {
        self.details = Some(details);
        self
    }
}

/// Configuration for audit logging.
///
/// # Fields and defaults
///
/// The contract stores a single `AuditConfig` instance. When no explicit
/// configuration has been written, [`AuditConfig::default`] is used:
///
/// | Field              | Type   | Default | Meaning                                                        |
/// |--------------------|--------|---------|----------------------------------------------------------------|
/// | `enabled`          | `bool` | `true`  | Whether audit logging is enabled.                              |
/// | `max_events`       | `u32`  | `1000`  | Maximum number of events retained in memory.                   |
/// | `log_unauthorized` | `bool` | `true`  | Whether unauthorized access attempts are recorded.             |
///
/// # Mutation authorization
///
/// `AuditConfig` may only be mutated by an authorized admin. Callers must
/// authenticate as the contract admin (or a role holding the audit-admin
/// permission) before any field is changed; see [`AuditConfig::assert_can_mutate`].
/// Unauthorized attempts are rejected and, when `log_unauthorized` is set,
/// recorded as an [`AuditEventType::UnauthorizedAttempt`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[contracttype]
pub struct AuditConfig {
    /// Whether audit logging is enabled. Default: `true`.
    pub enabled: bool,
    /// Maximum number of events to retain in memory. Default: `1000`.
    pub max_events: u32,
    /// Whether to log unauthorized attempts. Default: `true`.
    pub log_unauthorized: bool,
}

impl Default for AuditConfig {
    fn default() -> Self {
        AuditConfig {
            enabled: true,
            max_events: 1000,
            log_unauthorized: true,
        }
    }
}

impl AuditConfig {
    /// Create audit configuration with custom settings.
    #[must_use]
    pub fn custom(enabled: bool, max_events: u32, log_unauthorized: bool) -> Self {
        AuditConfig {
            enabled,
            max_events,
            log_unauthorized,
        }
    }

    /// Enforce that `caller` is authorized to mutate the audit configuration.
    ///
    /// Only the contract admin may mutate `AuditConfig`. This must be called
    /// before any field is changed so that unauthorized callers are rejected
    /// and cannot weaken the audit trail.
    ///
    /// # Panics
    ///
    /// Panics if `caller` is not the authorized admin.
    pub fn assert_can_mutate(caller: &Address, admin: &Address) {
        if caller != admin {
            panic!("unauthorized: only admin may mutate AuditConfig");
        }
    }
}

/// Audit event counter for statistics.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[contracttype]
pub struct AuditStats {
    pub total_events: u32,
    pub registrations: u32,
    pub removals: u32,
    pub verifications: u32,
    pub unauthorized_attempts: u32,
}

impl Default for AuditStats {
    fn default() -> Self {
        Self::new()
    }
}

impl AuditStats {
    /// Create new empty statistics.
    #[must_use]
    pub fn new() -> Self {
        AuditStats {
            total_events: 0,
            registrations: 0,
            removals: 0,
            verifications: 0,
            unauthorized_attempts: 0,
        }
    }

    /// Record an event in statistics.
    pub fn record_event(&mut self, event_type: AuditEventType) {
        self.total_events += 1;
        match event_type {
            AuditEventType::UserRegistered => self.registrations += 1,
            AuditEventType::UserRemoved => self.removals += 1,
            AuditEventType::UserVerified => self.verifications += 1,
            AuditEventType::UnauthorizedAttempt => self.unauthorized_attempts += 1,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use soroban_sdk::{
        testutils::{Address as _, Ledger as _},
        Env,
    };

    fn init_contract(env: &Env) -> (Address, Address) {
        env.mock_all_auths();
        let contract_id = env.register(crate::TrustBridgeContract, ());
        let admin = Address::generate(env);
        env.as_contract(&contract_id, || {
            crate::TrustBridgeContract::initialize(env.clone(), admin.clone()).unwrap();
        });
        (contract_id, admin)
    }

    #[test]
    fn default_config_documents_expected_values() {
        let config = AuditConfig::default();
        assert!(config.enabled);
        assert_eq!(config.max_events, 1000);
        assert!(config.log_unauthorized);
    }

    #[test]
    fn admin_can_mutate_config() {
        let env = Env::default();
        let admin = Address::generate(&env);
        // Should not panic for the authorized admin.
        AuditConfig::assert_can_mutate(&admin, &admin);
    }

    #[test]
    #[should_panic(expected = "unauthorized")]
    fn unauthorized_caller_cannot_mutate_config() {
        let env = Env::default();
        let admin = Address::generate(&env);
        let attacker = Address::generate(&env);
        AuditConfig::assert_can_mutate(&attacker, &admin);
    }

    #[test]
    fn audit_log_rotates_at_max_capacity() {
        let env = Env::default();
        let contract_id = env.register(crate::TrustBridgeContract, ());
        env.as_contract(&contract_id, || {
            let cap = crate::storage::MAX_AUDIT_LOG_ENTRIES as usize;
            for i in 0..(cap as u64 + 5) {
                crate::storage::push_audit_entry(
                    &env,
                    AuditLogEntry::new(AuditEventType::UserRegistered, i, None),
                );
            }
            let logs = crate::storage::get_audit_logs(&env);
            assert_eq!(logs.len(), cap as u32);
            // Oldest evicted: first retained entry carries timestamp 5.
            assert_eq!(logs.get(0).unwrap().timestamp, 5);
            // Newest retained: last entry carries timestamp cap+4.
            assert_eq!(logs.get(cap as u32 - 1).unwrap().timestamp, cap as u64 + 4);
            // Stats counters stay monotonic across eviction.
            let stats = crate::storage::get_audit_stats(&env);
            assert_eq!(stats.total_events, cap as u32 + 5);
            assert_eq!(stats.registrations, cap as u32 + 5);
            // get_audit_logs returns newest entries in order.
            let mut prev = logs.get(0).unwrap().timestamp;
            for entry in logs.iter().skip(1) {
                assert!(entry.timestamp > prev);
                prev = entry.timestamp;
            }
        });
    }

    #[test]
    fn admin_set_attestation_required_succeeds_and_is_idempotent_without_unauthorized_audit() {
        let env = Env::default();
        let (contract_id, admin) = init_contract(&env);

        assert!(!env.as_contract(&contract_id, || {
            crate::TrustBridgeContract::get_attestation_required(env.clone())
        }));

        env.as_contract(&contract_id, || {
            crate::TrustBridgeContract::set_attestation_required(env.clone(), admin.clone(), true)
                .unwrap();
        });
        assert!(env.as_contract(&contract_id, || {
            crate::TrustBridgeContract::get_attestation_required(env.clone())
        }));

        // Repeated identical call is idempotent.
        env.as_contract(&contract_id, || {
            crate::TrustBridgeContract::set_attestation_required(env.clone(), admin.clone(), true)
                .unwrap();
        });
        assert!(env.as_contract(&contract_id, || {
            crate::TrustBridgeContract::get_attestation_required(env.clone())
        }));

        env.as_contract(&contract_id, || {
            crate::TrustBridgeContract::set_attestation_required(env.clone(), admin.clone(), false)
                .unwrap();
        });
        assert!(!env.as_contract(&contract_id, || {
            crate::TrustBridgeContract::get_attestation_required(env.clone())
        }));

        env.as_contract(&contract_id, || {
            let stats = crate::TrustBridgeContract::get_audit_stats(env.clone());
            assert_eq!(stats.unauthorized_attempts, 0);
            for entry in crate::TrustBridgeContract::get_audit_logs(env.clone()).iter() {
                assert_ne!(entry.event_type, AuditEventType::UnauthorizedAttempt);
            }
        });
    }

    #[test]
    fn unauthorized_set_attestation_required_records_audit_attempt_and_preserves_flag() {
        let env = Env::default();
        let (contract_id, admin) = init_contract(&env);
        let attacker_enable = Address::generate(&env);
        let attacker_disable = Address::generate(&env);

        let (baseline_stats, baseline_len) = env.as_contract(&contract_id, || {
            (
                crate::TrustBridgeContract::get_audit_stats(env.clone()),
                crate::TrustBridgeContract::get_audit_logs(env.clone()).len(),
            )
        });

        env.ledger().with_mut(|li| li.timestamp = 1_700_000_100);
        let res = env.as_contract(&contract_id, || {
            crate::TrustBridgeContract::set_attestation_required(
                env.clone(),
                attacker_enable.clone(),
                true,
            )
        });
        assert_eq!(res, Err(crate::ContractError::NotAuthorized));
        assert!(!env.as_contract(&contract_id, || {
            crate::TrustBridgeContract::get_attestation_required(env.clone())
        }));

        env.as_contract(&contract_id, || {
            let stats = crate::TrustBridgeContract::get_audit_stats(env.clone());
            assert_eq!(
                stats.unauthorized_attempts,
                baseline_stats.unauthorized_attempts + 1
            );
            assert_eq!(stats.total_events, baseline_stats.total_events + 1);

            let logs = crate::TrustBridgeContract::get_audit_logs(env.clone());
            assert_eq!(logs.len(), baseline_len + 1);
            let last = logs.get(baseline_len).unwrap();
            assert_eq!(last.event_type, AuditEventType::UnauthorizedAttempt);
            assert_eq!(last.timestamp, 1_700_000_100);
            assert_eq!(last.actor, Some(attacker_enable.clone()));
            assert_eq!(last.target_username, None);
            assert_eq!(last.target_address, None);
            assert_eq!(
                last.details,
                Some(String::from_str(&env, "set_attestation_required"))
            );
        });

        // Admin enables the gate; a second unauthorized caller tries to disable it.
        env.as_contract(&contract_id, || {
            crate::TrustBridgeContract::set_attestation_required(env.clone(), admin.clone(), true)
                .unwrap();
        });
        let len_before_second = env.as_contract(&contract_id, || {
            crate::TrustBridgeContract::get_audit_logs(env.clone()).len()
        });
        env.ledger().with_mut(|li| li.timestamp = 1_700_000_200);
        let res2 = env.as_contract(&contract_id, || {
            crate::TrustBridgeContract::set_attestation_required(
                env.clone(),
                attacker_disable.clone(),
                false,
            )
        });
        assert_eq!(res2, Err(crate::ContractError::NotAuthorized));
        assert!(env.as_contract(&contract_id, || {
            crate::TrustBridgeContract::get_attestation_required(env.clone())
        }));

        env.as_contract(&contract_id, || {
            let stats2 = crate::TrustBridgeContract::get_audit_stats(env.clone());
            assert_eq!(
                stats2.unauthorized_attempts,
                baseline_stats.unauthorized_attempts + 2
            );
            let logs2 = crate::TrustBridgeContract::get_audit_logs(env.clone());
            assert_eq!(logs2.len(), len_before_second + 1);
            let last2 = logs2.get(len_before_second).unwrap();
            assert_eq!(last2.event_type, AuditEventType::UnauthorizedAttempt);
            assert_eq!(last2.timestamp, 1_700_000_200);
            assert_eq!(last2.actor, Some(attacker_disable.clone()));
            assert_eq!(last2.target_username, None);
            assert_eq!(last2.target_address, None);
            assert_eq!(
                last2.details,
                Some(String::from_str(&env, "set_attestation_required"))
            );
        });
    }

    #[test]
    fn non_admin_rbac_roles_and_guardian_cannot_set_attestation_required_and_are_audited() {
        let env = Env::default();
        let (contract_id, _admin) = init_contract(&env);
        let upgrader = Address::generate(&env);
        let verifier = Address::generate(&env);
        let revoker = Address::generate(&env);
        let guardian = Address::generate(&env);

        env.as_contract(&contract_id, || {
            crate::TrustBridgeContract::set_role(
                env.clone(),
                upgrader.clone(),
                crate::storage::Role::Upgrader,
            )
            .unwrap();
        });
        env.as_contract(&contract_id, || {
            crate::TrustBridgeContract::set_role(
                env.clone(),
                verifier.clone(),
                crate::storage::Role::Verifier,
            )
            .unwrap();
        });
        env.as_contract(&contract_id, || {
            crate::TrustBridgeContract::set_role(
                env.clone(),
                revoker.clone(),
                crate::storage::Role::Revoker,
            )
            .unwrap();
        });
        env.as_contract(&contract_id, || {
            crate::TrustBridgeContract::set_guardian(env.clone(), guardian.clone()).unwrap();
        });

        // Self-validate that all privileged non-admin roles and guardian were assigned.
        env.as_contract(&contract_id, || {
            assert_eq!(
                crate::TrustBridgeContract::get_role(env.clone(), upgrader.clone()),
                Some(crate::storage::Role::Upgrader)
            );
            assert_eq!(
                crate::TrustBridgeContract::get_role(env.clone(), verifier.clone()),
                Some(crate::storage::Role::Verifier)
            );
            assert_eq!(
                crate::TrustBridgeContract::get_role(env.clone(), revoker.clone()),
                Some(crate::storage::Role::Revoker)
            );
            assert_eq!(
                crate::TrustBridgeContract::get_guardian(env.clone()),
                Some(guardian.clone())
            );
        });

        let (baseline_stats, before_len) = env.as_contract(&contract_id, || {
            (
                crate::TrustBridgeContract::get_audit_stats(env.clone()),
                crate::TrustBridgeContract::get_audit_logs(env.clone()).len(),
            )
        });

        let callers = [
            upgrader.clone(),
            verifier.clone(),
            revoker.clone(),
            guardian.clone(),
        ];
        for (idx, actor) in callers.iter().enumerate() {
            env.ledger()
                .with_mut(|li| li.timestamp = 1_700_001_000 + idx as u64);
            let res = env.as_contract(&contract_id, || {
                crate::TrustBridgeContract::set_attestation_required(
                    env.clone(),
                    actor.clone(),
                    true,
                )
            });
            assert_eq!(res, Err(crate::ContractError::NotAuthorized));
            assert!(!env.as_contract(&contract_id, || {
                crate::TrustBridgeContract::get_attestation_required(env.clone())
            }));
        }

        env.as_contract(&contract_id, || {
            let stats = crate::TrustBridgeContract::get_audit_stats(env.clone());
            assert_eq!(
                stats.unauthorized_attempts,
                baseline_stats.unauthorized_attempts + 4
            );

            let logs = crate::TrustBridgeContract::get_audit_logs(env.clone());
            assert_eq!(logs.len(), before_len + 4);
            for (idx, actor) in callers.iter().enumerate() {
                let entry = logs.get(before_len + u32::try_from(idx).unwrap()).unwrap();
                assert_eq!(entry.event_type, AuditEventType::UnauthorizedAttempt);
                assert_eq!(entry.actor, Some(actor.clone()));
                assert_eq!(entry.target_username, None);
                assert_eq!(entry.target_address, None);
                assert_eq!(entry.timestamp, 1_700_001_000 + idx as u64);
                assert_eq!(
                    entry.details,
                    Some(String::from_str(&env, "set_attestation_required"))
                );
            }
        });
    }

    #[test]
    fn unauthorized_set_attestation_required_respects_audit_config_suppression() {
        let env = Env::default();
        let (contract_id, admin) = init_contract(&env);
        let attacker = Address::generate(&env);

        // Suppress unauthorized logging only.
        env.as_contract(&contract_id, || {
            crate::TrustBridgeContract::set_audit_config(
                env.clone(),
                admin.clone(),
                true,
                100,
                false,
            )
            .unwrap();
        });
        let before_logs = env.as_contract(&contract_id, || {
            crate::TrustBridgeContract::get_audit_logs(env.clone()).len()
        });
        let res = env.as_contract(&contract_id, || {
            crate::TrustBridgeContract::set_attestation_required(
                env.clone(),
                attacker.clone(),
                true,
            )
        });
        assert_eq!(res, Err(crate::ContractError::NotAuthorized));
        env.as_contract(&contract_id, || {
            assert!(!crate::TrustBridgeContract::get_attestation_required(
                env.clone()
            ));
            assert_eq!(
                crate::TrustBridgeContract::get_audit_stats(env.clone()).unauthorized_attempts,
                0
            );
            assert_eq!(
                crate::TrustBridgeContract::get_audit_logs(env.clone()).len(),
                before_logs
            );
        });

        // Disable audit logging globally while log_unauthorized is true.
        env.as_contract(&contract_id, || {
            crate::TrustBridgeContract::set_audit_config(
                env.clone(),
                admin.clone(),
                false,
                100,
                true,
            )
            .unwrap();
        });
        let before_logs_disabled = env.as_contract(&contract_id, || {
            crate::TrustBridgeContract::get_audit_logs(env.clone()).len()
        });
        let res2 = env.as_contract(&contract_id, || {
            crate::TrustBridgeContract::set_attestation_required(
                env.clone(),
                attacker.clone(),
                true,
            )
        });
        assert_eq!(res2, Err(crate::ContractError::NotAuthorized));
        env.as_contract(&contract_id, || {
            assert!(!crate::TrustBridgeContract::get_attestation_required(
                env.clone()
            ));
            assert_eq!(
                crate::TrustBridgeContract::get_audit_stats(env.clone()).unauthorized_attempts,
                0
            );
            assert_eq!(
                crate::TrustBridgeContract::get_audit_logs(env.clone()).len(),
                before_logs_disabled
            );
        });

        // Re-enable auditing and confirm unauthorized attempts resume recording.
        env.as_contract(&contract_id, || {
            crate::TrustBridgeContract::set_audit_config(
                env.clone(),
                admin.clone(),
                true,
                100,
                true,
            )
            .unwrap();
        });
        let before_logs_reenabled = env.as_contract(&contract_id, || {
            crate::TrustBridgeContract::get_audit_logs(env.clone()).len()
        });
        let res3 = env.as_contract(&contract_id, || {
            crate::TrustBridgeContract::set_attestation_required(
                env.clone(),
                attacker.clone(),
                true,
            )
        });
        assert_eq!(res3, Err(crate::ContractError::NotAuthorized));
        env.as_contract(&contract_id, || {
            assert_eq!(
                crate::TrustBridgeContract::get_audit_stats(env.clone()).unauthorized_attempts,
                1
            );
            let logs = crate::TrustBridgeContract::get_audit_logs(env.clone());
            assert_eq!(logs.len(), before_logs_reenabled + 1);
            let last = logs.get(before_logs_reenabled).unwrap();
            assert_eq!(last.event_type, AuditEventType::UnauthorizedAttempt);
            assert_eq!(last.actor, Some(attacker.clone()));
            assert_eq!(last.target_username, None);
            assert_eq!(last.target_address, None);
            assert_eq!(
                last.details,
                Some(String::from_str(&env, "set_attestation_required"))
            );
        });
    }

    #[test]
    fn set_attestation_required_uninitialized_and_paused_audit_behavior() {
        let env = Env::default();
        env.mock_all_auths();

        // Uninitialized contract fails before any audit entry is written.
        let uninit_id = env.register(crate::TrustBridgeContract, ());
        let caller = Address::generate(&env);
        env.as_contract(&uninit_id, || {
            assert_eq!(
                crate::TrustBridgeContract::set_attestation_required(
                    env.clone(),
                    caller.clone(),
                    true
                ),
                Err(crate::ContractError::NotInitialized)
            );
            assert!(crate::TrustBridgeContract::get_audit_logs(env.clone()).is_empty());
            assert_eq!(
                crate::TrustBridgeContract::get_audit_stats(env.clone()).total_events,
                0
            );
        });

        // Paused contract still rejects unauthorized callers and records the attempt.
        let (contract_id, _admin) = init_contract(&env);
        let attacker = Address::generate(&env);
        env.as_contract(&contract_id, || {
            crate::TrustBridgeContract::pause(env.clone(), 1).unwrap();
            assert!(crate::TrustBridgeContract::is_paused(env.clone()));
        });
        let before_len = env.as_contract(&contract_id, || {
            crate::TrustBridgeContract::get_audit_logs(env.clone()).len()
        });
        let res = env.as_contract(&contract_id, || {
            crate::TrustBridgeContract::set_attestation_required(
                env.clone(),
                attacker.clone(),
                true,
            )
        });
        assert_eq!(res, Err(crate::ContractError::NotAuthorized));
        env.as_contract(&contract_id, || {
            assert!(crate::TrustBridgeContract::is_paused(env.clone()));
            assert!(!crate::TrustBridgeContract::get_attestation_required(
                env.clone()
            ));
            assert_eq!(
                crate::TrustBridgeContract::get_audit_stats(env.clone()).unauthorized_attempts,
                1
            );
            let logs = crate::TrustBridgeContract::get_audit_logs(env.clone());
            assert_eq!(logs.len(), before_len + 1);
            let last = logs.get(before_len).unwrap();
            assert_eq!(last.event_type, AuditEventType::UnauthorizedAttempt);
            assert_eq!(last.actor, Some(attacker));
            assert_eq!(last.target_username, None);
            assert_eq!(last.target_address, None);
            assert_eq!(
                last.details,
                Some(String::from_str(&env, "set_attestation_required"))
            );
        });
    }

    #[test]
    #[should_panic]
    fn set_attestation_required_enforces_host_require_auth_without_mock_all_auths() {
        let env = Env::default();
        let contract_id = env.register(crate::TrustBridgeContract, ());
        let admin = Address::generate(&env);
        env.as_contract(&contract_id, || {
            crate::TrustBridgeContract::initialize(env.clone(), admin.clone()).unwrap();
        });

        // No auths mocked: even supplying the admin address must abort at require_auth().
        let client = crate::TrustBridgeContractClient::new(&env, &contract_id);
        client.set_attestation_required(&admin, &true);
    }
}
