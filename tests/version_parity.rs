//! Version parity checks (Issue #975).
//!
//! `CONTRACT_VERSION` in `src/lib.rs` must match the crate version exposed via
//! `env!("CARGO_PKG_VERSION")` and the top versioned heading in `CHANGELOG.md`
//! so releases cannot ship with a stale on-chain version.
//!
//! It also drives `is_compatible` through the generated contract client
//! (Issue #1083): same version, deployed patch/minor/major upgrades, client
//! requirements newer than the deployment (downgrade), and malformed input,
//! and checks that the entry point agrees with the `src/version.rs` feature
//! gates (`supports_batch_verify`, `supports_cross_contract_reads`). The rule
//! is documented in `docs/ABI.md` § Semver compatibility policy and
//! `docs/DEPLOYMENT.md` § Client compatibility handshake.
//!
//! Run with:
//! `cargo test --test version_parity`
//! `./scripts/check_version_parity.sh`

const CHANGELOG: &str = include_str!("../CHANGELOG.md");

use soroban_sdk::{testutils::Address as _, Address, Env};
use trustbridge_contract::{
    ContractError, TrustBridgeContract, TrustBridgeContractClient, Version, CONTRACT_VERSION,
};

fn parse_semver(text: &str) -> Option<(u32, u32, u32)> {
    let mut parts = text.trim().split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

fn top_changelog_version(markdown: &str) -> Option<(u32, u32, u32)> {
    markdown.lines().find_map(|line| {
        let rest = line.strip_prefix("## [")?;
        let end = rest.find(']')?;
        parse_semver(&rest[..end])
    })
}

fn check_version_parity(
    contract: (u32, u32, u32),
    cargo_version: &str,
    changelog: &str,
) -> Result<(), &'static str> {
    let cargo = parse_semver(cargo_version)
        .ok_or("Cargo.toml package version is not valid semver")?;
    if contract != cargo {
        return Err("CONTRACT_VERSION does not match Cargo.toml package version");
    }
    let changelog_top =
        top_changelog_version(changelog).ok_or("CHANGELOG.md has no top versioned heading")?;
    if changelog_top != contract {
        return Err("top CHANGELOG.md heading does not match CONTRACT_VERSION");
    }
    Ok(())
}

/// Happy path: the compile-time contract constant, Cargo package version and
/// top CHANGELOG heading all agree.
#[test]
fn contract_version_matches_cargo_and_changelog() {
    let contract = CONTRACT_VERSION.to_tuple();
    check_version_parity(contract, env!("CARGO_PKG_VERSION"), CHANGELOG).unwrap();

    let cargo = parse_semver(env!("CARGO_PKG_VERSION")).unwrap();
    assert_eq!(
        contract, cargo,
        "CONTRACT_VERSION must match env!(\"CARGO_PKG_VERSION\")"
    );
    assert_eq!(
        top_changelog_version(CHANGELOG),
        Some(contract),
        "top CHANGELOG.md heading must match CONTRACT_VERSION"
    );
}

/// Failure path 1: a stale Cargo.toml package version is rejected.
#[test]
fn stale_cargo_version_is_rejected() {
    let err = check_version_parity(
        Version::new(1, 1, 0).to_tuple(),
        "0.1.0",
        "## [1.1.0] - 2026-09-26\n",
    )
    .unwrap_err();
    assert_eq!(err, "CONTRACT_VERSION does not match Cargo.toml package version");
}

/// Failure path 2: a stale top CHANGELOG heading is rejected.
#[test]
fn stale_changelog_top_heading_is_rejected() {
    let err = check_version_parity(
        Version::new(1, 1, 0).to_tuple(),
        "1.1.0",
        "## [1.2.0] - Unreleased\n\n### Added\n",
    )
    .unwrap_err();
    assert_eq!(err, "top CHANGELOG.md heading does not match CONTRACT_VERSION");
}

/// Failure path 3: a malformed/missing version heading is rejected instead of
/// silently passing parity.
#[test]
fn malformed_version_inputs_are_rejected() {
    assert_eq!(
        check_version_parity(
            Version::new(1, 1, 0).to_tuple(),
            "not-semver",
            "## [1.1.0] - 2026-09-26\n",
        ),
        Err("Cargo.toml package version is not valid semver")
    );
    assert_eq!(
        check_version_parity(
            Version::new(1, 1, 0).to_tuple(),
            "1.1.0",
            "# Changelog\n\n## [banana]\n",
        ),
        Err("CHANGELOG.md has no top versioned heading")
    );
}

// ── is_compatible through the contract client (Issue #1083) ─────────────────

/// Minimum version of the `batch_verify` gate (`BATCH_VERIFY_MIN_VERSION`).
const BATCH_VERIFY_GATE: (u32, u32, u32) = (1, 1, 0);
/// Minimum version of the cross-contract read gate
/// (`CROSS_CONTRACT_READ_MIN_VERSION`).
const CROSS_CONTRACT_READ_GATE: (u32, u32, u32) = (1, 0, 0);

fn setup() -> (Env, TrustBridgeContractClient<'static>) {
    let env = Env::default();
    let admin = Address::generate(&env);
    let contract_id = env.register(TrustBridgeContract, ());
    let client = TrustBridgeContractClient::new(&env, &contract_id);
    env.mock_all_auths();
    client.initialize(&admin);
    (env, client)
}

/// Deploys and migrates the stored version to `deployed`.
fn deployed_at(deployed: (u32, u32, u32)) -> (Env, TrustBridgeContractClient<'static>) {
    let (env, client) = setup();
    if deployed != CONTRACT_VERSION.to_tuple() {
        client.migrate(&deployed);
    }
    assert_eq!(client.version(), deployed);
    (env, client)
}

fn compatible(client: &TrustBridgeContractClient<'_>, required: (u32, u32, u32)) -> bool {
    client.is_compatible(&required.0, &required.1, &required.2)
}

/// Asserts each `(required, expected)` pair against the client and against
/// `Version::is_compatible_with`, so the entry point and the library rule
/// cannot drift.
fn assert_rule(client: &TrustBridgeContractClient<'_>, cases: &[((u32, u32, u32), bool)]) {
    let deployed = Version::from_tuple(client.version());
    for &(required, expected) in cases {
        assert_eq!(
            compatible(client, required),
            expected,
            "deployed {deployed:?}, required {required:?}"
        );
        assert_eq!(
            deployed.is_compatible_with(Version::from_tuple(required)),
            expected,
            "Version::is_compatible_with disagrees for required {required:?}"
        );
    }
}

/// Happy path: a client requiring exactly the deployed version is compatible.
#[test]
fn is_compatible_same_version() {
    let (_env, client) = setup();
    assert_eq!(client.version(), CONTRACT_VERSION.to_tuple());
    let (major, minor, patch) = client.version();
    assert!(client.is_compatible(&major, &minor, &patch));
}

/// A deployment upgraded by a patch release still serves older clients and
/// rejects clients that need a later patch.
#[test]
fn is_compatible_after_patch_upgrade() {
    let (_env, client) = deployed_at((1, 1, 1));
    assert_rule(
        &client,
        &[
            ((1, 1, 0), true),
            ((1, 1, 1), true),
            ((1, 1, 2), false),
            ((1, 2, 0), false),
        ],
    );
}

/// A deployment upgraded by a minor release serves any lower minor/patch of
/// the same major and rejects higher ones.
#[test]
fn is_compatible_after_minor_upgrade() {
    let (_env, client) = deployed_at((1, 2, 0));
    assert_rule(
        &client,
        &[
            ((1, 0, 0), true),
            ((1, 1, 0), true),
            ((1, 1, 99), true),
            ((1, 2, 0), true),
            ((1, 2, 1), false),
            ((1, 3, 0), false),
        ],
    );
}

/// A major bump on either side: a newer deployed major satisfies any lower
/// required major; a client requiring the next major is rejected.
#[test]
fn is_compatible_major_bump() {
    let (_env, client) = setup();
    assert_rule(&client, &[((2, 0, 0), false), ((2, 1, 0), false)]);

    let (_env, client) = deployed_at((2, 0, 0));
    assert_rule(
        &client,
        &[
            ((1, 1, 0), true),
            ((1, 99, 99), true),
            ((2, 0, 0), true),
            ((2, 0, 1), false),
            ((3, 0, 0), false),
        ],
    );
}

/// Failure path: a client that requires a newer version than the one
/// deployed (i.e. the deployment is a downgrade for that client) is rejected
/// at every component, and the deployment cannot be migrated backwards.
#[test]
fn is_compatible_rejects_older_deployment() {
    let (_env, client) = setup();
    let (major, minor, patch) = client.version();
    assert_rule(
        &client,
        &[
            ((major, minor, patch + 1), false),
            ((major, minor + 1, 0), false),
            ((major + 1, 0, 0), false),
            ((major, minor.saturating_sub(1), 0), true),
            ((0, 9, 9), true),
        ],
    );

    // Migrating down is refused and leaves the handshake unchanged.
    assert_eq!(
        client.try_migrate(&(1, 0, 0)),
        Err(Ok(ContractError::InvalidVersion))
    );
    assert_eq!(
        client.try_migrate(&(major, minor, patch)),
        Err(Ok(ContractError::InvalidVersion))
    );
    assert_eq!(client.version(), (major, minor, patch));
    assert!(client.is_compatible(&major, &minor, &patch));
}

/// Failure path: malformed or extreme input never panics and never reports
/// compatibility with a version the deployment cannot be. `0.0.0` is the
/// lowest possible minimum and is always satisfied.
#[test]
fn is_compatible_malformed_input() {
    let (_env, client) = setup();
    assert_rule(
        &client,
        &[
            ((u32::MAX, 0, 0), false),
            ((u32::MAX, u32::MAX, u32::MAX), false),
            ((1, u32::MAX, 0), false),
            ((1, 1, u32::MAX), false),
            ((0, u32::MAX, u32::MAX), true),
            ((0, 0, 0), true),
        ],
    );
}

/// An instance that has not been initialized reports the build constant, so
/// the handshake answers the same as a fresh deployment.
#[test]
fn is_compatible_before_initialize_uses_build_version() {
    let env = Env::default();
    let contract_id = env.register(TrustBridgeContract, ());
    let client = TrustBridgeContractClient::new(&env, &contract_id);
    assert_eq!(client.version(), CONTRACT_VERSION.to_tuple());
    let (major, minor, patch) = CONTRACT_VERSION.to_tuple();
    assert!(client.is_compatible(&major, &minor, &patch));
    assert!(!client.is_compatible(&major, &minor, &(patch + 1)));
}

/// `is_compatible` agrees with the `src/version.rs` feature gates for every
/// deployed version: asking for a gate's minimum version returns the same
/// answer as `supports_batch_verify` / `supports_cross_contract_reads`.
#[test]
fn is_compatible_agrees_with_version_feature_gates() {
    // The gates themselves.
    assert!(Version::from_tuple(BATCH_VERIFY_GATE).supports_batch_verify());
    assert!(!Version::new(1, 0, 9).supports_batch_verify());
    assert!(Version::from_tuple(CROSS_CONTRACT_READ_GATE).supports_cross_contract_reads());
    assert!(!Version::new(0, 9, 9).supports_cross_contract_reads());

    for deployed in [CONTRACT_VERSION.to_tuple(), (1, 1, 1), (1, 2, 0), (2, 0, 0)] {
        let (_env, client) = deployed_at(deployed);
        let version = Version::from_tuple(client.version());
        assert_eq!(
            compatible(&client, BATCH_VERIFY_GATE),
            version.supports_batch_verify(),
            "batch_verify gate disagrees at {deployed:?}"
        );
        assert_eq!(
            compatible(&client, CROSS_CONTRACT_READ_GATE),
            version.supports_cross_contract_reads(),
            "cross-contract read gate disagrees at {deployed:?}"
        );
        // Every version this contract can be deployed at supports both.
        assert!(compatible(&client, BATCH_VERIFY_GATE));
        assert!(compatible(&client, CROSS_CONTRACT_READ_GATE));
    }
}
