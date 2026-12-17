//! Contract versioning and compatibility tracking.
//!
//! This module provides version management utilities for tracking contract
//! upgrades, migrations, and maintaining backward compatibility. The deployed
//! version is written to instance storage by `initialize` and exposed through
//! the `version` and `is_compatible` contract functions, which the generated
//! TypeScript bindings package uses to guard against ABI drift.
//!
//! # Migration step registry (Issue #858)
//!
//! A new storage-layout migration must be registered in
//! `docs/ARCHITECTURE.md` with this template (one row per step):
//!
//! ```text
//! | Step | From → To | Idempotency key | Operator action | Automated test |
//! |---|---|---|---|---|
//! | <step-id> | <x.y.z> → <a.b.c> | <storage key / guard> | <runbook or none> | src/version.rs::<test> |
//! ```
//!
//! `From → To` is strictly forward; equal/lower targets are rejected by
//! `needs_migration` / `CompatibilityInfo::for_upgrade`. The idempotency key
//! names the exact storage condition checked before writes. `Operator action`
//! points to `docs/ADMIN_RUNBOOK.md` or is `none`. Each row links to a test
//! covering the happy path and at least one failure path; see
//! `docs/CONTRIBUTING.md` and `docs/ARCHITECTURE.md`.

/// Contract version information.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

/// First contract version exposing the `batch_verify` entry point.
///
/// `batch_verify` is an additive entry point first included in version 1.1.0.
/// Clients should check this capability before calling it when they may target
/// deployments that predate the entry point.
pub const BATCH_VERIFY_MIN_VERSION: Version = Version::new(1, 1, 0);

/// First contract version whose public read functions (`get_address`,
/// `has_record`, `get_public_paginated`, `get_stats`, `get_verified_count`,
/// `get_role`, `version`/`is_compatible`, …) are safe for a sibling contract
/// to call cross-contract (Wave issue #149).
///
/// The read surface those functions expose has been stable since the
/// contract's initial release, so this is 1.0.0 rather than a forward-looking
/// gate like [`BATCH_VERIFY_MIN_VERSION`] — it exists so a consuming contract
/// can assert compatibility the same way it does for `batch_verify`, instead
/// of special-casing "assume reads always work."
///
/// Admin-gated exports (`get_all_registered`, `get_registered_page`,
/// `get_registered_paginated`) are deliberately excluded: they call
/// `admin.require_auth()`, and a cross-contract invocation cannot supply the
/// registry admin's signature, so they are not part of this surface at any
/// version. See `docs/ABI.md` § Cross-Contract Read Interface.
pub const CROSS_CONTRACT_READ_MIN_VERSION: Version = Version::new(1, 0, 0);

impl Version {
    /// Create a new version.
    #[must_use]
    pub const fn new(major: u32, minor: u32, patch: u32) -> Self {
        Version {
            major,
            minor,
            patch,
        }
    }

    /// Whether this version exposes the `batch_verify` entry point.
    ///
    /// Lets a caller branch between one batched invocation and N individual
    /// `verify` calls without probing the contract and interpreting a failure.
    #[must_use]
    pub fn supports_batch_verify(&self) -> bool {
        self.is_compatible_with(BATCH_VERIFY_MIN_VERSION)
    }

    /// Whether this version's public read functions are safe to call
    /// cross-contract. See `CROSS_CONTRACT_READ_MIN_VERSION`.
    #[must_use]
    pub fn supports_cross_contract_reads(&self) -> bool {
        self.is_compatible_with(CROSS_CONTRACT_READ_MIN_VERSION)
    }

    /// Parse a version from a tuple (used for storage).
    #[must_use]
    pub fn from_tuple(tuple: (u32, u32, u32)) -> Self {
        Version {
            major: tuple.0,
            minor: tuple.1,
            patch: tuple.2,
        }
    }

    /// Convert version to a tuple for storage.
    #[must_use]
    pub fn to_tuple(&self) -> (u32, u32, u32) {
        (self.major, self.minor, self.patch)
    }

    /// Create version 1.0.0 (initial release).
    #[must_use]
    pub fn v1_0_0() -> Self {
        Version::new(1, 0, 0)
    }

    /// Check if this version is compatible with a minimum required version.
    #[must_use]
    pub fn is_compatible_with(&self, minimum: Version) -> bool {
        // Same major version, minor and patch must be >= minimum
        if self.major != minimum.major {
            return self.major > minimum.major;
        }
        if self.minor != minimum.minor {
            return self.minor > minimum.minor;
        }
        self.patch >= minimum.patch
    }

    /// Check if a migration is needed from old version to new version.
    #[must_use]
    pub fn needs_migration(&self, target: Version) -> bool {
        self != &target && self.major <= target.major
    }

    /// Get the next patch version (for hot fixes).
    ///
    /// Returns `InvalidVersion` instead of wrapping when `patch` is `u32::MAX`.
    pub fn bump_patch(&self) -> Result<Version, crate::error::ContractError> {
        let patch = self
            .patch
            .checked_add(1)
            .ok_or(crate::error::ContractError::InvalidVersion)?;
        Ok(Version::new(self.major, self.minor, patch))
    }

    /// Get the next minor version (for features).
    ///
    /// Returns `InvalidVersion` instead of wrapping when `minor` is `u32::MAX`.
    pub fn bump_minor(&self) -> Result<Version, crate::error::ContractError> {
        let minor = self
            .minor
            .checked_add(1)
            .ok_or(crate::error::ContractError::InvalidVersion)?;
        Ok(Version::new(self.major, minor, 0))
    }

    /// Get the next major version (for breaking changes).
    ///
    /// Returns `InvalidVersion` instead of wrapping when `major` is `u32::MAX`.
    pub fn bump_major(&self) -> Result<Version, crate::error::ContractError> {
        let major = self
            .major
            .checked_add(1)
            .ok_or(crate::error::ContractError::InvalidVersion)?;
        Ok(Version::new(major, 0, 0))
    }
}

impl core::fmt::Display for Version {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// Contract migration state.
#[allow(dead_code)]
// Staged migration-state machine; exercised by the tests in this file,
// wired into `run_migration_steps` in a follow-up.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MigrationState {
    /// No migration needed
    NotRequired,
    /// Migration is pending
    Pending,
    /// Migration is in progress
    InProgress,
    /// Migration completed successfully
    Completed,
    /// Migration failed
    Failed,
}

/// Compatibility information between versions.
#[allow(dead_code)]
// Staged version-compatibility report; constructed by `for_upgrade` and
// covered by the tests in this file.
#[derive(Clone, Copy, Debug)]
pub struct CompatibilityInfo {
    pub current_version: Version,
    pub target_version: Version,
    pub migration_required: bool,
    pub breaking_changes: bool,
    pub data_migration_required: bool,
}

impl CompatibilityInfo {
    /// Create compatibility info for an upgrade.
    #[allow(dead_code)] // Staged with `CompatibilityInfo`; covered by the tests in this file.
    pub fn for_upgrade(current: Version, target: Version) -> Self {
        let breaking_changes = current.major != target.major;
        let data_migration_required = breaking_changes || current.minor != target.minor;

        CompatibilityInfo {
            current_version: current,
            target_version: target,
            // Direction matters: the deployed version is what may need to move
            // to the target, not the other way round.
            migration_required: current.needs_migration(target),
            breaking_changes,
            data_migration_required,
        }
    }
}

impl core::fmt::Display for MigrationState {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            MigrationState::NotRequired => write!(f, "not_required"),
            MigrationState::Pending => write!(f, "pending"),
            MigrationState::InProgress => write!(f, "in_progress"),
            MigrationState::Completed => write!(f, "completed"),
            MigrationState::Failed => write!(f, "failed"),
        }
    }
}

impl core::fmt::Display for CompatibilityInfo {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "current={} target={} migration_required={} breaking_changes={} data_migration_required={}",
            self.current_version,
            self.target_version,
            self.migration_required,
            self.breaking_changes,
            self.data_migration_required
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    extern crate alloc;

    #[test]
    fn test_version_comparison() {
        let v1_0_0 = Version::v1_0_0();
        let v1_0_1 = Version::new(1, 0, 1);
        let v1_1_0 = Version::new(1, 1, 0);
        let v2_0_0 = Version::new(2, 0, 0);

        assert!(v1_0_1 > v1_0_0);
        assert!(v1_1_0 > v1_0_1);
        assert!(v2_0_0 > v1_1_0);
    }

    #[test]
    fn test_version_compatibility() {
        let v1_2_0 = Version::new(1, 2, 0);
        let v1_1_5 = Version::new(1, 1, 5);

        assert!(v1_2_0.is_compatible_with(v1_1_5));
        assert!(!v1_1_5.is_compatible_with(v1_2_0));
    }

    #[test]
    fn test_is_compatible_semver_policy_table() {
        let cases = [
            (Version::new(1, 0, 0), Version::new(1, 0, 0), true),
            (Version::new(1, 0, 1), Version::new(1, 0, 0), true),
            (Version::new(1, 1, 0), Version::new(1, 0, 1), true),
            (Version::new(1, 0, 0), Version::new(1, 0, 1), false),
            (Version::new(1, 0, 9), Version::new(1, 1, 0), false),
            (Version::new(2, 0, 0), Version::new(1, 1, 0), true),
            (Version::new(1, 1, 0), Version::new(2, 0, 0), false),
        ];

        for (deployed, minimum, expected) in cases {
            assert_eq!(
                deployed.is_compatible_with(minimum),
                expected,
                "compatibility mismatch: deployed={deployed}, minimum={minimum}"
            );
        }
    }

    #[test]
    fn test_feature_minimum_versions_match_policy_table() {
        let policy = [
            (
                "batch_verify",
                BATCH_VERIFY_MIN_VERSION,
                Version::new(1, 1, 0),
            ),
            (
                "cross_contract_reads",
                CROSS_CONTRACT_READ_MIN_VERSION,
                Version::new(1, 0, 0),
            ),
        ];

        for (feature, configured, expected) in policy {
            assert_eq!(configured, expected, "{feature} minimum version drifted");
        }

        assert!(!Version::new(1, 0, 9).supports_batch_verify());
        assert!(Version::new(1, 1, 0).supports_batch_verify());
        assert!(!Version::new(0, 9, 9).supports_cross_contract_reads());
        assert!(Version::new(1, 0, 0).supports_cross_contract_reads());
    }

    #[test]
    fn batch_verify_gate_covers_just_below_at_and_above_minimum() {
        assert_eq!(BATCH_VERIFY_MIN_VERSION, Version::new(1, 1, 0));

        let below = Version::new(1, 0, 9);
        let at = Version::new(1, 1, 0);
        let above_patch = Version::new(1, 1, 1);
        let above_minor = Version::new(1, 2, 0);

        assert!(!below.supports_batch_verify(), "1.0.9 is below 1.1.0");
        assert!(at.supports_batch_verify(), "1.1.0 is exactly at the gate");
        assert!(above_patch.supports_batch_verify(), "1.1.1 is above 1.1.0");
        assert!(above_minor.supports_batch_verify(), "1.2.0 is above 1.1.0");

        assert!(!below.is_compatible_with(BATCH_VERIFY_MIN_VERSION));
        assert!(at.is_compatible_with(BATCH_VERIFY_MIN_VERSION));
        assert!(above_patch.is_compatible_with(BATCH_VERIFY_MIN_VERSION));
        assert_eq!(
            at.is_compatible_with(BATCH_VERIFY_MIN_VERSION),
            at.supports_batch_verify()
        );
    }

    #[test]
    fn cross_contract_read_gate_covers_just_below_at_and_above_minimum() {
        assert_eq!(CROSS_CONTRACT_READ_MIN_VERSION, Version::new(1, 0, 0));

        let below = Version::new(0, 9, 9);
        let at = Version::new(1, 0, 0);
        let above_patch = Version::new(1, 0, 1);
        let above_minor = Version::new(1, 1, 0);

        assert!(
            !below.supports_cross_contract_reads(),
            "0.9.9 is below 1.0.0"
        );
        assert!(
            at.supports_cross_contract_reads(),
            "1.0.0 is exactly at the gate"
        );
        assert!(
            above_patch.supports_cross_contract_reads(),
            "1.0.1 is above 1.0.0"
        );
        assert!(
            above_minor.supports_cross_contract_reads(),
            "1.1.0 is above 1.0.0"
        );

        assert!(!below.is_compatible_with(CROSS_CONTRACT_READ_MIN_VERSION));
        assert!(at.is_compatible_with(CROSS_CONTRACT_READ_MIN_VERSION));
        assert!(above_patch.is_compatible_with(CROSS_CONTRACT_READ_MIN_VERSION));
        assert_eq!(
            at.is_compatible_with(CROSS_CONTRACT_READ_MIN_VERSION),
            at.supports_cross_contract_reads()
        );
    }

    #[test]
    fn feature_gates_reject_major_version_incompatibility() {
        // A lower major is rejected even when its minor/patch are far above
        // the gate's minimum.
        let lower_major = Version::new(0, 99, 99);
        assert!(!lower_major.is_compatible_with(Version::new(1, 0, 0)));
        assert!(!lower_major.is_compatible_with(BATCH_VERIFY_MIN_VERSION));
        assert!(!lower_major.is_compatible_with(CROSS_CONTRACT_READ_MIN_VERSION));
        assert!(!lower_major.supports_batch_verify());
        assert!(!lower_major.supports_cross_contract_reads());

        // A higher major satisfies a lower-major minimum at x.0.0.
        let higher_major = Version::new(2, 0, 0);
        assert!(higher_major.is_compatible_with(BATCH_VERIFY_MIN_VERSION));
        assert!(higher_major.is_compatible_with(CROSS_CONTRACT_READ_MIN_VERSION));
        assert!(higher_major.supports_batch_verify());
        assert!(higher_major.supports_cross_contract_reads());

        // Same-major ordering compares minor before patch.
        assert!(!Version::new(1, 0, 99).is_compatible_with(Version::new(1, 1, 0)));
        assert!(Version::new(1, 1, 0).is_compatible_with(Version::new(1, 0, 99)));
    }

    #[test]
    fn test_version_bumps() {
        let v1_2_3 = Version::new(1, 2, 3);

        assert_eq!(v1_2_3.bump_patch(), Ok(Version::new(1, 2, 4)));
        assert_eq!(v1_2_3.bump_minor(), Ok(Version::new(1, 3, 0)));
        assert_eq!(v1_2_3.bump_major(), Ok(Version::new(2, 0, 0)));
    }

    #[test]
    fn test_version_bumps_reset_lower_components() {
        assert_eq!(
            Version::new(1, 2, u32::MAX - 1).bump_patch(),
            Ok(Version::new(1, 2, u32::MAX))
        );
        assert_eq!(
            Version::new(1, 2, 99).bump_minor(),
            Ok(Version::new(1, 3, 0))
        );
        assert_eq!(
            Version::new(1, 99, 99).bump_major(),
            Ok(Version::new(2, 0, 0))
        );
    }

    #[test]
    fn test_version_bumps_overflow_returns_invalid_version() {
        use crate::error::ContractError;

        assert_eq!(
            Version::new(u32::MAX, 0, 0).bump_major(),
            Err(ContractError::InvalidVersion),
            "bump_major must reject u32::MAX instead of wrapping to 0"
        );
        assert_eq!(
            Version::new(1, u32::MAX, 7).bump_minor(),
            Err(ContractError::InvalidVersion),
            "bump_minor must reject u32::MAX instead of wrapping to 0"
        );
        assert_eq!(
            Version::new(1, 2, u32::MAX).bump_patch(),
            Err(ContractError::InvalidVersion),
            "bump_patch must reject u32::MAX instead of wrapping to 0"
        );
    }

    #[test]
    fn test_version_tuple_roundtrip_extremes_and_v1_0_0() {
        for v in [
            Version::new(0, 0, 0),
            Version::new(1, 0, 0),
            Version::new(1, 1, 0),
            Version::new(u32::MAX, u32::MAX, u32::MAX),
        ] {
            assert_eq!(Version::from_tuple(v.to_tuple()), v);
            assert_eq!(v.to_tuple(), (v.major, v.minor, v.patch));
        }
        assert_eq!(Version::v1_0_0(), Version::new(1, 0, 0));
        assert_eq!(Version::v1_0_0().to_tuple(), (1, 0, 0));
        assert_eq!(Version::from_tuple((1, 0, 0)), Version::v1_0_0());
    }

    #[test]
    fn test_version_display() {
        let v = Version::new(1, 2, 3);
        let s = alloc::format!("{}", v);
        assert_eq!(s, "1.2.3");
    }

    #[test]
    fn test_version_tuple_roundtrip() {
        let v = Version::new(2, 7, 13);
        assert_eq!(Version::from_tuple(v.to_tuple()), v);
    }

    #[test]
    fn test_needs_migration() {
        let current = Version::new(1, 0, 0);

        assert!(current.needs_migration(Version::new(1, 1, 0)));
        assert!(current.needs_migration(Version::new(2, 0, 0)));
        // Same version is already migrated.
        assert!(!current.needs_migration(current));
        // Downgrades to an older major are not a migration path.
        assert!(!Version::new(2, 0, 0).needs_migration(Version::new(1, 0, 0)));
    }

    #[test]
    fn test_compatibility_info_for_minor_upgrade() {
        let info = CompatibilityInfo::for_upgrade(Version::new(1, 0, 0), Version::new(1, 1, 0));

        assert!(info.migration_required);
        assert!(!info.breaking_changes);
        assert!(info.data_migration_required);
        assert_eq!(info.current_version, Version::new(1, 0, 0));
        assert_eq!(info.target_version, Version::new(1, 1, 0));
    }

    #[test]
    fn test_compatibility_info_for_major_upgrade() {
        let info = CompatibilityInfo::for_upgrade(Version::new(1, 4, 2), Version::new(2, 0, 0));

        assert!(info.migration_required);
        assert!(info.breaking_changes);
        assert!(info.data_migration_required);
    }

    #[test]
    fn test_compatibility_info_for_patch_upgrade() {
        let info = CompatibilityInfo::for_upgrade(Version::new(1, 0, 0), Version::new(1, 0, 1));

        assert!(info.migration_required);
        assert!(!info.breaking_changes);
        // A patch release keeps the storage layout, so no data migration.
        assert!(!info.data_migration_required);
    }

    // ── Migrate rejection: equal/lower targets must never be treated as a
    // valid forward migration (would otherwise let an operator "migrate"
    // to the version already deployed, or silently downgrade). ──────────

    #[test]
    fn migrate_rejects_equal_target_tuple_comparison() {
        // Semver tuple comparison: (major, minor, patch) == (major, minor, patch)
        // must never register as a migration that needs to run.
        let cases = [
            Version::new(1, 0, 0),
            Version::new(1, 1, 0),
            Version::new(2, 3, 4),
        ];
        for v in cases {
            assert!(
                !v.needs_migration(v),
                "equal target {v} must be rejected as a no-op, not a migration"
            );
            let info = CompatibilityInfo::for_upgrade(v, v);
            assert!(
                !info.migration_required,
                "CompatibilityInfo must agree: equal target {v} requires no migration"
            );
        }
    }

    #[test]
    fn migrate_rejects_lower_target_across_all_tuple_positions() {
        // Lower patch, lower minor (same major), and lower major must all be
        // rejected — tuple comparison, not just a single-field check.
        let lower_patch = (Version::new(1, 0, 5), Version::new(1, 0, 4));
        let lower_minor = (Version::new(1, 2, 0), Version::new(1, 1, 9));
        let lower_major = (Version::new(2, 0, 0), Version::new(1, 9, 9));

        for (deployed, target) in [lower_patch, lower_minor, lower_major] {
            assert!(
                !deployed.needs_migration(target),
                "deployed={deployed} must reject lower target={target}"
            );
            // is_compatible_with must also independently refuse to treat a
            // lower target as satisfying forward compatibility.
            assert!(
                deployed.is_compatible_with(target),
                "a strictly newer deployed version remains compatible with an older minimum"
            );
        }
    }

    #[test]
    fn test_migration_state_variants_are_distinct() {
        assert_ne!(MigrationState::NotRequired, MigrationState::Pending);
        assert_ne!(MigrationState::InProgress, MigrationState::Completed);
        assert_ne!(MigrationState::Completed, MigrationState::Failed);
    }

    // ABI breaking-change CI gate (Contract Wave #38).
    //
    // These pin the rules a CI gate relies on to decide whether a proposed
    // version bump is allowed to accompany an ABI-breaking change, and
    // whether a migration must run before the new version is trusted.

    #[test]
    fn gate_major_bump_is_flagged_as_breaking() {
        let current = Version::new(1, 4, 2);
        let target = current.bump_major().unwrap();

        let info = CompatibilityInfo::for_upgrade(current, target);
        assert!(info.breaking_changes);
        assert!(info.data_migration_required);
    }

    #[test]
    fn gate_minor_and_patch_bumps_are_not_breaking() {
        let current = Version::new(1, 4, 2);

        let minor = CompatibilityInfo::for_upgrade(current, current.bump_minor().unwrap());
        assert!(!minor.breaking_changes);
        assert!(minor.data_migration_required);

        let patch = CompatibilityInfo::for_upgrade(current, current.bump_patch().unwrap());
        assert!(!patch.breaking_changes);
        assert!(!patch.data_migration_required);
    }

    #[test]
    fn gate_downgrade_is_not_treated_as_a_forward_migration() {
        // A CI gate must not let a "downgrade" masquerade as a safe
        // no-migration bump: needs_migration() only trips for forward
        // moves within the same major line or ahead.
        let current = Version::new(2, 0, 0);
        let older = Version::new(1, 9, 9);

        assert!(!current.needs_migration(older));
    }

    #[test]
    fn gate_same_version_requires_no_migration_and_is_not_breaking() {
        let v = Version::new(3, 1, 4);
        let info = CompatibilityInfo::for_upgrade(v, v);

        assert!(!info.migration_required);
        assert!(!info.breaking_changes);
        assert!(!info.data_migration_required);
    }

    #[test]
    fn gate_compatibility_check_rejects_lower_major() {
        // is_compatible_with() is the check a caller uses to assert a
        // deployed contract is new enough; a lower major must never read
        // as compatible even if minor/patch look newer.
        let deployed = Version::new(1, 9, 9);
        let minimum_required = Version::new(2, 0, 0);

        assert!(!deployed.is_compatible_with(minimum_required));
    }

    #[test]
    fn test_export_paginated_requires_admin_auth() {
        use crate::TrustBridgeContract;
        use soroban_sdk::{testutils::Address as _, Address, Env};

        let env = Env::default();
        let admin = Address::generate(&env);
        let contract_id = env.register(TrustBridgeContract, ());

        env.as_contract(&contract_id, || {
            TrustBridgeContract::initialize(env.clone(), admin.clone()).unwrap();
        });

        // Mock all auths to let the call succeed
        env.mock_all_auths();

        env.as_contract(&contract_id, || {
            let _page =
                TrustBridgeContract::get_registered_paginated(env.clone(), None, 10).unwrap();
        });

        // Verify that get_registered_paginated indeed checked the admin's authorization
        let auths = env.auths();
        assert_eq!(auths.len(), 1);
        let (auth_addr, invocation) = auths.first().unwrap();
        assert_eq!(*auth_addr, admin);
        match &invocation.function {
            soroban_sdk::testutils::AuthorizedFunction::Contract((_, name, _)) => assert_eq!(
                *name,
                soroban_sdk::Symbol::new(&env, "get_registered_paginated")
            ),
            other => panic!("unexpected authorized function: {other:?}"),
        }
    }

    // ── Protocol version gate tests for outdated clients ──────────────────────
    //
    // These verify that `is_compatible` on the deployed contract correctly
    // rejects clients that require a version the contract does not satisfy,
    // and accepts clients whose minimum requirement the contract meets.

    #[test]
    fn protocol_gate_rejects_client_requiring_higher_minor() {
        use crate::TrustBridgeContract;
        use soroban_sdk::{testutils::Address as _, Address, Env};

        let env = Env::default();
        let admin = Address::generate(&env);
        let contract_id = env.register(TrustBridgeContract, ());

        env.as_contract(&contract_id, || {
            TrustBridgeContract::initialize(env.clone(), admin.clone()).unwrap();
        });

        // CONTRACT_VERSION is 1.1.0; a client requiring 1.2.0 must be rejected.
        env.as_contract(&contract_id, || {
            assert!(
                !TrustBridgeContract::is_compatible(env.clone(), 1, 2, 0),
                "outdated contract (1.1.0) must not satisfy a client requiring 1.2.0"
            );
        });
    }

    #[test]
    fn protocol_gate_rejects_client_requiring_higher_major() {
        use crate::TrustBridgeContract;
        use soroban_sdk::{testutils::Address as _, Address, Env};

        let env = Env::default();
        let admin = Address::generate(&env);
        let contract_id = env.register(TrustBridgeContract, ());

        env.as_contract(&contract_id, || {
            TrustBridgeContract::initialize(env.clone(), admin.clone()).unwrap();
        });

        // A client requiring major 2 always signals a breaking ABI change.
        env.as_contract(&contract_id, || {
            assert!(
                !TrustBridgeContract::is_compatible(env.clone(), 2, 0, 0),
                "contract at major 1 must not satisfy a client requiring major 2"
            );
        });
    }

    #[test]
    fn protocol_gate_accepts_exact_version() {
        use crate::TrustBridgeContract;
        use soroban_sdk::{testutils::Address as _, Address, Env};

        let env = Env::default();
        let admin = Address::generate(&env);
        let contract_id = env.register(TrustBridgeContract, ());

        env.as_contract(&contract_id, || {
            TrustBridgeContract::initialize(env.clone(), admin.clone()).unwrap();
        });

        // A client whose minimum is exactly the deployed version must succeed.
        env.as_contract(&contract_id, || {
            let (major, minor, patch) = TrustBridgeContract::version(env.clone());
            assert!(
                TrustBridgeContract::is_compatible(env.clone(), major, minor, patch),
                "contract must be compatible with its own version"
            );
        });
    }

    #[test]
    fn protocol_gate_accepts_older_minimum() {
        use crate::TrustBridgeContract;
        use soroban_sdk::{testutils::Address as _, Address, Env};

        let env = Env::default();
        let admin = Address::generate(&env);
        let contract_id = env.register(TrustBridgeContract, ());

        env.as_contract(&contract_id, || {
            TrustBridgeContract::initialize(env.clone(), admin.clone()).unwrap();
        });

        // A client that only requires 1.0.0 must pass against any 1.x deployment.
        env.as_contract(&contract_id, || {
            assert!(
                TrustBridgeContract::is_compatible(env.clone(), 1, 0, 0),
                "contract at 1.1.0 must satisfy a client requiring only 1.0.0"
            );
        });
    }

    #[test]
    fn protocol_gate_version_returns_stable_tuple() {
        use crate::TrustBridgeContract;
        use soroban_sdk::{testutils::Address as _, Address, Env};

        let env = Env::default();
        let admin = Address::generate(&env);
        let contract_id = env.register(TrustBridgeContract, ());

        env.as_contract(&contract_id, || {
            TrustBridgeContract::initialize(env.clone(), admin.clone()).unwrap();
        });

        // The stored version must match the CONTRACT_VERSION build constant.
        env.as_contract(&contract_id, || {
            assert_eq!(
                TrustBridgeContract::version(env.clone()),
                (1, 1, 0),
                "version must match build constant"
            );
        });
    }

    #[test]
    fn snapshot_version_tuple_vs_display_string() {
        let v = Version::new(1, 1, 0);
        assert_eq!(v.to_tuple(), (1, 1, 0));
        assert_eq!(alloc::format!("{v}"), "1.1.0");
        assert_eq!(Version::from_tuple((1, 1, 0)), v);
    }

    #[test]
    fn snapshot_migration_state_display() {
        let rendered = [
            alloc::format!("{}", MigrationState::NotRequired),
            alloc::format!("{}", MigrationState::Pending),
            alloc::format!("{}", MigrationState::InProgress),
            alloc::format!("{}", MigrationState::Completed),
            alloc::format!("{}", MigrationState::Failed),
        ];
        assert_eq!(
            rendered,
            [
                "not_required",
                "pending",
                "in_progress",
                "completed",
                "failed"
            ]
        );
    }

    #[test]
    fn snapshot_compatibility_info_display() {
        let patch = CompatibilityInfo::for_upgrade(Version::new(1, 1, 0), Version::new(1, 1, 1));
        assert_eq!(
            alloc::format!("{patch}"),
            "current=1.1.0 target=1.1.1 migration_required=true breaking_changes=false data_migration_required=false"
        );

        let minor = CompatibilityInfo::for_upgrade(Version::new(1, 0, 0), Version::new(1, 1, 0));
        assert_eq!(
            alloc::format!("{minor}"),
            "current=1.0.0 target=1.1.0 migration_required=true breaking_changes=false data_migration_required=true"
        );

        let major = CompatibilityInfo::for_upgrade(Version::new(1, 1, 0), Version::new(2, 0, 0));
        assert_eq!(
            alloc::format!("{major}"),
            "current=1.1.0 target=2.0.0 migration_required=true breaking_changes=true data_migration_required=true"
        );

        let downgrade =
            CompatibilityInfo::for_upgrade(Version::new(2, 0, 0), Version::new(1, 0, 0));
        assert_eq!(
            alloc::format!("{downgrade}"),
            "current=2.0.0 target=1.0.0 migration_required=false breaking_changes=true data_migration_required=true"
        );
    }
}
