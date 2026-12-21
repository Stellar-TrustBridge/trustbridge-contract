//! Boundary tests for `is_username_valid` and `max_username_len` through the
//! generated contract client (Issue #1082).
//!
//! Clients pre-validate usernames with `is_username_valid` and size inputs
//! with `max_username_len`. If either disagrees with `register`, a dashboard
//! shows the wrong error or accepts a name the contract refuses. These tests
//! pin the boundaries (lengths 1, 38, 39, 40, empty, oversized), the hyphen
//! rules, uppercase, and non-ASCII input, and assert that `register` rejects
//! **exactly** what `is_username_valid` rejects — with `InvalidUsername` —
//! and accepts everything else.
//!
//! The rule itself is documented in `docs/REGISTRY_INVARIANTS.md`
//! § Username validation parity; the wider Unicode corpus lives in
//! `tests/homoglyph_corpus.rs`.
//!
//! Run with: `cargo test --test username_validation_boundaries`

#![cfg(test)]

use soroban_sdk::{testutils::Address as _, Address, Env, String, Vec};
use trustbridge_contract::{ContractError, TrustBridgeContract, TrustBridgeContractClient};

fn setup() -> (Env, TrustBridgeContractClient<'static>) {
    let env = Env::default();
    let admin = Address::generate(&env);
    let contract_id = env.register(TrustBridgeContract, ());
    let client = TrustBridgeContractClient::new(&env, &contract_id);
    env.mock_all_auths();
    client.initialize(&admin);
    (env, client)
}

fn s(env: &Env, text: &str) -> String {
    String::from_str(env, text)
}

fn repeat(ch: char, n: usize) -> std::string::String {
    core::iter::repeat(ch).take(n).collect()
}

/// Registers `name` to a fresh address and returns the contract result.
fn try_register(
    env: &Env,
    client: &TrustBridgeContractClient<'_>,
    name: &str,
) -> Result<(), ContractError> {
    let owner = Address::generate(env);
    match client.try_register(&s(env, name), &owner, &Vec::new(env)) {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => panic!("register({name:?}) returned an unconvertible value: {e:?}"),
        Err(Ok(e)) => Err(e),
        Err(Err(e)) => panic!("register({name:?}) failed at the host level: {e:?}"),
    }
}

/// Inputs `is_username_valid` must accept.
fn accepted_corpus() -> std::vec::Vec<std::string::String> {
    std::vec![
        "a".into(),
        "7".into(),
        repeat('a', 38),
        repeat('b', 39),
        "al-ice".into(),
        "a-b-c-d".into(),
        "al_ice".into(),
        "a__b".into(),
        "Alice".into(),
        "ALICE".into(),
        "OctoCat-42".into(),
        std::format!("{}Z", repeat('Q', 38)),
    ]
}

/// Inputs `is_username_valid` must reject.
fn rejected_corpus() -> std::vec::Vec<std::string::String> {
    std::vec![
        // Empty and oversized.
        "".into(),
        repeat('a', 40),
        repeat('A', 40),
        repeat('a', 64),
        repeat('a', 65),
        repeat('a', 256),
        // Leading / trailing / consecutive hyphens.
        "-alice".into(),
        "alice-".into(),
        "-".into(),
        "--".into(),
        "al--ice".into(),
        "a---b".into(),
        std::format!("-{}", repeat('a', 38)),
        std::format!("{}-", repeat('a', 38)),
        // Leading / trailing underscore and other punctuation.
        "_alice".into(),
        "alice_".into(),
        "al ice".into(),
        " alice".into(),
        "alice ".into(),
        "al.ice".into(),
        "al@ice".into(),
        "al/ice".into(),
        // Non-ASCII: accents, Cyrillic homoglyph, zero-width, full-width, emoji.
        "alicé".into(),
        "\u{0430}lice".into(),
        "al\u{200B}ice".into(),
        "\u{FF41}\u{FF4C}\u{FF49}\u{FF43}\u{FF45}".into(),
        "alice\u{1F600}".into(),
        "é".into(),
        // Non-ASCII that fits within 39 bytes must still be rejected, and a
        // multi-byte tail must not sneak a 40-byte name past the length check.
        std::format!("{}é", repeat('a', 37)),
        std::format!("{}é", repeat('a', 38)),
    ]
}

/// `max_username_len` reports the guard the contract actually enforces.
#[test]
fn max_username_len_is_39_and_matches_the_enforced_boundary() {
    let (env, client) = setup();
    let max = client.max_username_len();
    assert_eq!(max, 39);

    let at_max = repeat('a', max as usize);
    let over_max = repeat('a', max as usize + 1);
    assert!(client.is_username_valid(&s(&env, &at_max)));
    assert!(!client.is_username_valid(&s(&env, &over_max)));
    assert_eq!(try_register(&env, &client, &at_max), Ok(()));
    assert_eq!(
        try_register(&env, &client, &over_max),
        Err(ContractError::InvalidUsername)
    );
}

/// Lengths 1, 38, 39 are accepted; 40 and empty are rejected.
#[test]
fn is_username_valid_length_boundaries() {
    let (env, client) = setup();
    for (len, expected) in [(1, true), (38, true), (39, true), (40, false)] {
        let name = repeat('x', len);
        assert_eq!(
            client.is_username_valid(&s(&env, &name)),
            expected,
            "length {len}"
        );
    }
    assert!(!client.is_username_valid(&s(&env, "")));
}

/// Hyphens are allowed only between alphanumerics, never doubled.
#[test]
fn is_username_valid_hyphen_rules() {
    let (env, client) = setup();
    assert!(client.is_username_valid(&s(&env, "al-ice")));
    assert!(!client.is_username_valid(&s(&env, "-alice")));
    assert!(!client.is_username_valid(&s(&env, "alice-")));
    assert!(!client.is_username_valid(&s(&env, "al--ice")));
}

/// Uppercase is accepted (lookups are case-folded, not rejected).
#[test]
fn is_username_valid_accepts_uppercase() {
    let (env, client) = setup();
    assert!(client.is_username_valid(&s(&env, "Alice")));
    assert!(client.is_username_valid(&s(&env, "ALICE")));
    assert_eq!(try_register(&env, &client, "OctoCat"), Ok(()));
}

/// Any non-ASCII byte is rejected, even when the name is otherwise valid.
#[test]
fn is_username_valid_rejects_non_ascii() {
    let (env, client) = setup();
    for name in ["alicé", "\u{0430}lice", "al\u{200B}ice", "é"] {
        assert!(!client.is_username_valid(&s(&env, name)), "{name:?}");
        assert_eq!(
            try_register(&env, &client, name),
            Err(ContractError::InvalidUsername),
            "{name:?}"
        );
    }
}

/// Happy path: every accepted input is accepted by both entry points.
#[test]
fn register_accepts_everything_is_username_valid_accepts() {
    let (env, client) = setup();
    for name in accepted_corpus() {
        assert!(
            client.is_username_valid(&s(&env, &name)),
            "is_username_valid rejected {name:?}"
        );
        assert_eq!(
            try_register(&env, &client, &name),
            Ok(()),
            "register rejected {name:?} although is_username_valid accepts it"
        );
    }
}

/// Failure path: every rejected input is rejected by both entry points, and
/// `register` reports it as `InvalidUsername` (not a later guard).
#[test]
fn register_rejects_exactly_what_is_username_valid_rejects() {
    let (env, client) = setup();
    for name in rejected_corpus() {
        assert!(
            !client.is_username_valid(&s(&env, &name)),
            "is_username_valid accepted {name:?}"
        );
        assert_eq!(
            try_register(&env, &client, &name),
            Err(ContractError::InvalidUsername),
            "register disagreed with is_username_valid on {name:?}"
        );
    }
    // Nothing rejected was written.
    let stats = client.get_stats();
    assert_eq!(stats.total, 0);
}

/// No input passes one entry point and fails the other: sweep every length
/// from 0 to 41 across several fill patterns.
#[test]
fn is_username_valid_and_register_agree_on_length_sweep() {
    let (env, client) = setup();
    for len in 0..=41usize {
        for name in [
            repeat('z', len),
            repeat('Z', len),
            (0..len)
                .map(|i| if i % 2 == 1 { '-' } else { 'k' })
                .collect::<std::string::String>(),
            (0..len)
                .map(|i| if i % 2 == 1 { '_' } else { '9' })
                .collect::<std::string::String>(),
        ] {
            let valid = client.is_username_valid(&s(&env, &name));
            let registered = try_register(&env, &client, &name);
            if valid {
                assert_eq!(registered, Ok(()), "{name:?} (len {len})");
            } else {
                assert_eq!(
                    registered,
                    Err(ContractError::InvalidUsername),
                    "{name:?} (len {len})"
                );
            }
        }
    }
}
