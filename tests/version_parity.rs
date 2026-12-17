//! Version parity checks (Issue #975).
//!
//! `CONTRACT_VERSION` in `src/lib.rs` must match the crate version exposed via
//! `env!("CARGO_PKG_VERSION")` and the top versioned heading in `CHANGELOG.md`
//! so releases cannot ship with a stale on-chain version.
//!
//! Run with:
//! `cargo test --test version_parity`
//! `./scripts/check_version_parity.sh`

const CHANGELOG: &str = include_str!("../CHANGELOG.md");

use trustbridge_contract::{Version, CONTRACT_VERSION};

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
