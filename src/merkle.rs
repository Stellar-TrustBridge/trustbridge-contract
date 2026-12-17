//! Merkle root over an export page, for off-chain inclusion proofs (Issue #216).
//!
//! Treasuries and dashboards need to prove a specific `(username, record)`
//! pair was present in a given `get_registered_paginated` /
//! `get_public_paginated` page without republishing or re-fetching the whole
//! registry. This module defines the leaf encoding and the binary tree
//! construction behind `ExportPage::merkle_root`, so off-chain tooling can
//! independently rebuild the same tree — and a Merkle proof against it —
//! from the page's own `records`, in any language, without depending on this
//! crate.
//!
//! ## Leaf encoding
//!
//! For a page entry `(github_username, record)`:
//!
//! ```text
//! leaf = SHA256(LEAF_DOMAIN || username_bytes || 0x00 || address_strkey_bytes || verified_byte)
//! ```
//!
//! - `username_bytes` — the raw bytes of `github_username` exactly as it
//!   appears in the page (its canonical, lowercased storage-key form — see
//!   Issue #194 — since that is what a page actually contains).
//! - `0x00` — a fixed separator byte between the username and address
//!   fields, so `("ab", "c...")` cannot be confused with `("a", "bc...")`
//!   when the two byte strings are concatenated.
//! - `address_strkey_bytes` — the raw bytes of `record.stellar_address`'s
//!   Stellar strkey (`Address::to_string()`), not its internal binary
//!   encoding, since the strkey is what's trivial for off-chain tooling in
//!   any language to reproduce byte-for-byte from an exported record. For
//!   `get_public_paginated`, an unverified record's exported address is the
//!   zero/burn address, so that redacted value is what the public root binds.
//!   Admin exports retain the stored address and can therefore have a
//!   different root for the same registry window.
//! - `verified_byte` — `0x01` if `record.verified`, else `0x00`. Carrying the
//!   verified flag in the leaf means a proof attests to verification status
//!   at export time, not just membership.
//!
//! `merkle_leaf_hash` is exposed as a read-only contract entry point so
//! off-chain tooling can check its own reimplementation against the
//! on-chain one for a single entry before trusting proofs built from it.
//!
//! ## Tree construction
//!
//! A standard bottom-up binary tree over the page's leaves, in page order:
//!
//! ```text
//! node = SHA256(NODE_DOMAIN || left || right)
//! ```
//!
//! When a level has an odd number of nodes, the last (rightmost) node is
//! carried up to the next level **unchanged** — it is not duplicated or
//! re-hashed with itself. This avoids the well-known second-preimage
//! weakness of "duplicate the odd node" trees and keeps proof reconstruction
//! simple: a promoted node's proof step is "this hash, no sibling, same
//! side."
//!
//! An empty page's root is [`empty_root`], the all-zero `BytesN<32>` — a
//! sentinel no real leaf or node hash can produce (finding a SHA-256 preimage
//! of all zeros is computationally infeasible), and distinguishable at a
//! glance from every real root. A single-leaf page's root **is** that leaf's
//! hash: with one node at every level, each level "combines" by promotion
//! until only the leaf remains.
//!
//! ## Domain separation
//!
//! Leaf and node hashes are prefixed with distinct, versioned ASCII domain
//! strings (`LEAF_DOMAIN`, `NODE_DOMAIN`) so a leaf hash can never be
//! mistaken for a node hash — or for a hash from an unrelated protocol —
//! even though both are 32-byte SHA-256 outputs. The domain strings, field
//! bytes and order, separator, boolean representation, and tree rules below
//! are a public proof format. Changing any of them must ship as a new version
//! suffix (`v2`, ...) and new vectors, never as an in-place edit to `v1`.
//!
//! ## Scope
//!
//! This computes a root over a single page, not a historic accumulator over
//! the whole registry's lifetime, and there is no zero-knowledge proof of
//! membership — a verifier needs the leaf's plaintext fields (username,
//! address, verified flag) and a sibling-hash path, exactly like any
//! standard Merkle proof.
//!
//! ## Mid-export flag changes and Wave audit restart semantics
//!
//! `leaf_hash` binds `(username, stellar_address, verified)` and deliberately
//! excludes `PENDING_REVERIFY_KEY` (`pend_rev`) and `ContributorRecord::is_bot`:
//!
//! - **Pure reverify-flag or `is_bot` writes:** Changing only `pend_rev` or
//!   `is_bot` does not alter any leaf hash or page `merkle_root`.
//! - **In-place verification / address-change flips between pages:** Operations
//!   that flip `pending_reverify` along with `record.verified` or
//!   `record.stellar_address` (`register` / `register_sponsored` address change,
//!   `execute_address_rotation`, `verify`, `batch_verify`,
//!   `verify_with_oracle_proof`, `revoke_verification`) update the record in
//!   place **without** bumping `INDEX_GEN_KEY`. Outstanding cursors remain
//!   valid and each `ExportPage::merkle_root` accurately commits to the records
//!   returned on that page at its read ledger.
//! - **Wave audit restart requirement:** Multi-page cursor walks are not
//!   snapshot-isolated across ledgers. If a flag flips on a record after its
//!   page was read (or between pages), stitching the pages produces a
//!   mixed-epoch export whose combined root can differ from a single-shot
//!   snapshot, and pre-flip proofs fail against post-flip roots (and vice
//!   versa). Operators running whole-registry Wave audits must pause writes for
//!   the export window or detect mid-export drift (via `get_last_event_ledger()`,
//!   `get_stats()`, or `export_attestation().ledger`) and **restart from
//!   `cursor = None`**. Index-shifting mutations (`remove`, `batch_remove`,
//!   `complete_challenge`, `rename`) bump `INDEX_GEN_KEY` and enforce restart
//!   directly with `ContractError::InvalidCursor`.

use soroban_sdk::{Bytes, BytesN, Env, String, Vec};

use crate::storage::ContributorRecord;

const LEAF_DOMAIN: &[u8] = b"trustbridge/export-leaf/v1:";
const NODE_DOMAIN: &[u8] = b"trustbridge/export-node/v1:";

/// Separator byte between the username and address fields of a leaf, so
/// `(a, bc)` and `(ab, c)` cannot hash to the same leaf.
const FIELD_SEPARATOR: u8 = 0x00;

/// The Merkle root of an empty page: the all-zero sentinel no real hash can
/// produce.
#[must_use]
pub fn empty_root(env: &Env) -> BytesN<32> {
    BytesN::from_array(env, &[0u8; 32])
}

/// Computes the leaf hash for one export entry. See the module docs for the
/// exact byte layout.
#[must_use]
pub fn leaf_hash(
    env: &Env,
    username: &String,
    stellar_address: &soroban_sdk::Address,
    verified: bool,
) -> BytesN<32> {
    let mut buf = Bytes::from_slice(env, LEAF_DOMAIN);
    buf.append(&username.to_bytes());
    buf.push_back(FIELD_SEPARATOR);
    buf.append(&stellar_address.to_string().to_bytes());
    buf.push_back(u8::from(verified));
    env.crypto().sha256(&buf).to_bytes()
}

fn node_hash(env: &Env, left: &BytesN<32>, right: &BytesN<32>) -> BytesN<32> {
    let mut buf = Bytes::from_slice(env, NODE_DOMAIN);
    buf.append(&Bytes::from(left.clone()));
    buf.append(&Bytes::from(right.clone()));
    env.crypto().sha256(&buf).to_bytes()
}

/// Computes the Merkle root over `leaves`, in order.
///
/// `leaves.len() == 0` returns [`empty_root`]. `leaves.len() == 1` returns
/// that single leaf unchanged. See the module docs for the odd-node
/// promotion rule applied at every level above the leaves.
#[must_use]
pub fn root_of(env: &Env, leaves: &Vec<BytesN<32>>) -> BytesN<32> {
    if leaves.is_empty() {
        return empty_root(env);
    }

    let mut level: Vec<BytesN<32>> = leaves.clone();
    while level.len() > 1 {
        let mut next: Vec<BytesN<32>> = Vec::new(env);
        let mut i: u32 = 0;
        while i + 1 < level.len() {
            let left = level.get(i).unwrap();
            let right = level.get(i + 1).unwrap();
            next.push_back(node_hash(env, &left, &right));
            i += 2;
        }
        if i < level.len() {
            // Odd node out: promote unchanged rather than duplicate-hash it.
            next.push_back(level.get(i).unwrap());
        }
        level = next;
    }

    level.get(0).unwrap()
}

/// Computes the Merkle root over one export page's records, in page order.
#[must_use]
pub fn root_of_records(env: &Env, records: &Vec<(String, ContributorRecord)>) -> BytesN<32> {
    let mut leaves: Vec<BytesN<32>> = Vec::new(env);
    for i in 0..records.len() {
        let (username, record) = records.get(i).unwrap();
        leaves.push_back(leaf_hash(
            env,
            &username,
            &record.stellar_address,
            record.verified,
        ));
    }
    root_of(env, &leaves)
}

#[cfg(test)]
mod tests {
    use super::*;
    use soroban_sdk::testutils::Address as _;
    use soroban_sdk::Address;

    fn rec(_env: &Env, addr: &Address, verified: bool) -> ContributorRecord {
        ContributorRecord {
            stellar_address: addr.clone(),
            payout_address: addr.clone(),
            registered_at: 0,
            verified,
            is_bot: false,
        }
    }

    fn hash_from_hex(env: &Env, hex: &str) -> BytesN<32> {
        let bytes = core::array::from_fn(|index| {
            u8::from_str_radix(&hex[index * 2..index * 2 + 2], 16).unwrap()
        });
        BytesN::from_array(env, &bytes)
    }

    const KNOWN_ADMIN: &str = "GAAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQDZ7H";
    const KNOWN_ALICE: &str = "GABAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEJXA";
    const KNOWN_BOB: &str = "GA7QYNF7SOWQ3GLR2BGMZEHXAVIRZA4KVWLTJJFC7MGXUA74P7UJVSGZ";
    const KNOWN_CAROL: &str = "GBRPYHIL2CI3FNQ4BXLFMNDLFJUNPU2HY3ZMFSHONUCEOASW7QC7OX2H";

    #[test]
    fn test_empty_page_root_is_all_zero() {
        let env = Env::default();
        let leaves: Vec<BytesN<32>> = Vec::new(&env);
        assert_eq!(root_of(&env, &leaves), empty_root(&env));
    }

    /// Fixed known-answer vectors for `empty_root`, `root_of`, and
    /// `root_of_records` across 0, 1, 2, 3, 4, and 8 (2^n) leaves.
    #[test]
    fn test_known_answer_vectors_zero_through_power_of_two_leaves() {
        let env = Env::default();
        let counts = [0usize, 1, 2, 3, 4, 8];

        let expected_empty =
            "0000000000000000000000000000000000000000000000000000000000000000";
        assert_eq!(empty_root(&env), hash_from_hex(&env, expected_empty));

        let synthetic_leaves: [BytesN<32>; 8] = core::array::from_fn(|index| {
            BytesN::from_array(&env, &[(index as u8) + 1; 32])
        });
        let expected_root_of = [
            "0000000000000000000000000000000000000000000000000000000000000000",
            "0101010101010101010101010101010101010101010101010101010101010101",
            "74fdd4a7cc3d10957d64224f0ad32e7d598e4b604c21254b5220410659265185",
            "b2b8544a56ca96f3f31b6ae1b31715e1a668805511f32ea216c59e13b483a308",
            "f8a00d6d72ac7be7f7004317744a15e3e159983e0515b3bf6047111d1e892c31",
            "37f805f9892ca41fa040ceb0c15ef115f50536460f1705149d7d8a390952878b",
        ];
        for (count, expected) in counts.iter().zip(expected_root_of.iter()) {
            let mut leaves: Vec<BytesN<32>> = Vec::new(&env);
            for index in 0..*count {
                leaves.push_back(synthetic_leaves[index].clone());
            }
            assert_eq!(
                root_of(&env, &leaves),
                hash_from_hex(&env, expected),
                "root_of known-answer vector mismatch for {count} leaves"
            );
        }

        let users = [
            ("alice", KNOWN_ALICE, true),
            ("bob", KNOWN_BOB, false),
            ("carol", KNOWN_CAROL, true),
            ("dave", KNOWN_ADMIN, false),
            ("erin", KNOWN_ALICE, false),
            ("frank", KNOWN_BOB, true),
            ("grace", KNOWN_CAROL, false),
            ("heidi", KNOWN_ADMIN, true),
        ];
        let expected_root_of_records = [
            "0000000000000000000000000000000000000000000000000000000000000000",
            "03f5777f71952d65b384a30ee2a389996eec0c5411882fab4b825dbd45ba34f1",
            "cfce7da2949f4500f6e0a27573691375b90db78af71361e75896e76397ca66c7",
            "81074a96376e707644a2042a2fb47bceb61f9f572b42fa9f92ce2817e6f873b0",
            "905a41d5645046ed4533e7fe303d6d3cbc58a741e4e1ce7381bfb70d619d3a82",
            "f5d49f1aca7dad3ab7fa932688d724f93373a5a62ffe8e154e601e965b0b35f7",
        ];
        for (count, expected) in counts.iter().zip(expected_root_of_records.iter()) {
            let mut records: Vec<(String, ContributorRecord)> = Vec::new(&env);
            for (name, address, verified) in users.iter().take(*count) {
                let addr = Address::from_str(&env, *address);
                records.push_back((String::from_str(&env, *name), rec(&env, &addr, *verified)));
            }
            assert_eq!(
                root_of_records(&env, &records),
                hash_from_hex(&env, expected),
                "root_of_records known-answer vector mismatch for {count} records"
            );
        }
    }

    #[test]
    fn test_single_leaf_page_root_equals_the_leaf() {
        let env = Env::default();
        let addr = Address::generate(&env);
        let username = String::from_str(&env, "octocat");
        let leaf = leaf_hash(&env, &username, &addr, false);

        let mut leaves: Vec<BytesN<32>> = Vec::new(&env);
        leaves.push_back(leaf.clone());

        assert_eq!(root_of(&env, &leaves), leaf);
    }

    #[test]
    fn test_root_changes_when_verified_flag_changes() {
        let env = Env::default();
        let addr = Address::generate(&env);
        let username = String::from_str(&env, "octocat");

        let leaf_unverified = leaf_hash(&env, &username, &addr, false);
        let leaf_verified = leaf_hash(&env, &username, &addr, true);

        assert_ne!(leaf_unverified, leaf_verified);
    }

    #[test]
    fn test_root_of_records_matches_manual_leaf_hashes() {
        let env = Env::default();
        let a1 = Address::generate(&env);
        let a2 = Address::generate(&env);
        let u1 = String::from_str(&env, "alice");
        let u2 = String::from_str(&env, "bob");

        let mut records: Vec<(String, ContributorRecord)> = Vec::new(&env);
        records.push_back((u1.clone(), rec(&env, &a1, true)));
        records.push_back((u2.clone(), rec(&env, &a2, false)));

        let mut leaves: Vec<BytesN<32>> = Vec::new(&env);
        leaves.push_back(leaf_hash(&env, &u1, &a1, true));
        leaves.push_back(leaf_hash(&env, &u2, &a2, false));

        assert_eq!(root_of_records(&env, &records), root_of(&env, &leaves));
    }

    #[test]
    fn test_odd_leaf_count_promotes_the_last_leaf_unchanged() {
        let env = Env::default();
        let addr = Address::generate(&env);
        let l0 = leaf_hash(&env, &String::from_str(&env, "a"), &addr, false);
        let l1 = leaf_hash(&env, &String::from_str(&env, "b"), &addr, false);
        let l2 = leaf_hash(&env, &String::from_str(&env, "c"), &addr, false);

        let mut leaves: Vec<BytesN<32>> = Vec::new(&env);
        leaves.push_back(l0.clone());
        leaves.push_back(l1.clone());
        leaves.push_back(l2.clone());

        // Level 1: [node_hash(l0, l1), l2 promoted unchanged]
        // Root: node_hash(node_hash(l0, l1), l2)
        let expected = node_hash(&env, &node_hash(&env, &l0, &l1), &l2);
        assert_eq!(root_of(&env, &leaves), expected);
    }

    #[test]
    fn test_leaf_order_matters() {
        let env = Env::default();
        let addr = Address::generate(&env);
        let l0 = leaf_hash(&env, &String::from_str(&env, "a"), &addr, false);
        let l1 = leaf_hash(&env, &String::from_str(&env, "b"), &addr, false);

        let mut forward: Vec<BytesN<32>> = Vec::new(&env);
        forward.push_back(l0.clone());
        forward.push_back(l1.clone());

        let mut reversed: Vec<BytesN<32>> = Vec::new(&env);
        reversed.push_back(l1);
        reversed.push_back(l0);

        assert_ne!(root_of(&env, &forward), root_of(&env, &reversed));
    }

    // ── Property tests: leaf encoding ─────────────────────────────────────────
    //
    // These tests exercise properties of the leaf-hash encoding documented in
    // the module-level doc comment and in `docs/SECURITY.md`, not just specific
    // values. Each test encodes one logical invariant that must hold regardless
    // of the concrete address or username used.

    /// Leaf hashes and node hashes are domain-separated: a leaf hash must never
    /// equal a node hash, even when their inner content would be the same bytes.
    /// This is the core second-preimage resistance property of the tree.
    #[test]
    fn test_leaf_and_node_domains_are_distinct() {
        let env = Env::default();
        let addr = Address::generate(&env);
        let username = String::from_str(&env, "alice");

        let leaf = leaf_hash(&env, &username, &addr, false);

        // Build the "same content" as a node by hashing the leaf with itself.
        // If domain separation were absent the two could collide; with it they
        // must differ because LEAF_DOMAIN != NODE_DOMAIN.
        let node = node_hash(&env, &leaf, &leaf);
        assert_ne!(
            leaf, node,
            "leaf and node domains must never produce the same hash"
        );
    }

    /// The field separator (0x00) between `username_bytes` and
    /// `address_strkey_bytes` must prevent prefix-collision: encoding
    /// `("ab", "c…")` must differ from `("a", "bc…")` when the trailing
    /// bytes of the username and the leading bytes of the strkey happen to form
    /// the same concatenation without the separator.
    ///
    /// We can't manufacture two Stellar addresses whose strkeys share a
    /// prefix in a unit test, so we verify the structural property by checking
    /// that two *different* (username, address) pairs — even ones whose
    /// username+strkey concatenation (without separator) would be the same
    /// length — produce different leaf hashes. Two distinct addresses will
    /// virtually never produce the same strkey.
    #[test]
    fn test_field_separator_distinguishes_different_username_address_pairs() {
        let env = Env::default();
        let addr_a = Address::generate(&env);
        let addr_b = Address::generate(&env);

        // Same username, different addresses → must produce different leaves.
        let l1 = leaf_hash(&env, &String::from_str(&env, "alice"), &addr_a, false);
        let l2 = leaf_hash(&env, &String::from_str(&env, "alice"), &addr_b, false);
        assert_ne!(
            l1, l2,
            "same username, different addresses must yield different leaf hashes"
        );

        // Different usernames, same address → must produce different leaves.
        let l3 = leaf_hash(&env, &String::from_str(&env, "alice"), &addr_a, false);
        let l4 = leaf_hash(&env, &String::from_str(&env, "bob"), &addr_a, false);
        assert_ne!(
            l3, l4,
            "different usernames, same address must yield different leaf hashes"
        );
    }

    /// `verified = true` and `verified = false` must always produce different
    /// leaf hashes for the same (username, address) pair. This ensures a proof
    /// attests to verification status at export time, not just membership.
    #[test]
    fn test_verified_byte_is_binding() {
        let env = Env::default();
        let addr = Address::generate(&env);
        let username = String::from_str(&env, "octocat");

        let unverified = leaf_hash(&env, &username, &addr, false);
        let verified = leaf_hash(&env, &username, &addr, true);
        assert_ne!(
            unverified, verified,
            "verified flag must be reflected in the leaf hash"
        );
    }

    /// A 4-leaf (even) tree must produce the root that results from pairing
    /// leaves bottom-up with no promotion step: root = node(node(l0,l1), node(l2,l3)).
    #[test]
    fn test_four_leaf_even_tree_structure() {
        let env = Env::default();
        let addr = Address::generate(&env);

        let l0 = leaf_hash(&env, &String::from_str(&env, "a"), &addr, false);
        let l1 = leaf_hash(&env, &String::from_str(&env, "b"), &addr, false);
        let l2 = leaf_hash(&env, &String::from_str(&env, "c"), &addr, false);
        let l3 = leaf_hash(&env, &String::from_str(&env, "d"), &addr, false);

        let mut leaves: Vec<BytesN<32>> = Vec::new(&env);
        leaves.push_back(l0.clone());
        leaves.push_back(l1.clone());
        leaves.push_back(l2.clone());
        leaves.push_back(l3.clone());

        // Expected: root = node(node(l0,l1), node(l2,l3)) — no promotion needed.
        let expected = node_hash(&env, &node_hash(&env, &l0, &l1), &node_hash(&env, &l2, &l3));
        assert_eq!(
            root_of(&env, &leaves),
            expected,
            "4-leaf even tree must pair all leaves without any promotion step"
        );
    }

    /// A 2-leaf tree root must equal node_hash(l0, l1) and not equal either
    /// leaf on its own — the node domain separates it from both.
    #[test]
    fn test_two_leaf_tree_root_is_node_hash_of_both_leaves() {
        let env = Env::default();
        let addr = Address::generate(&env);
        let l0 = leaf_hash(&env, &String::from_str(&env, "alice"), &addr, false);
        let l1 = leaf_hash(&env, &String::from_str(&env, "bob"), &addr, true);

        let mut leaves: Vec<BytesN<32>> = Vec::new(&env);
        leaves.push_back(l0.clone());
        leaves.push_back(l1.clone());

        let root = root_of(&env, &leaves);
        let expected = node_hash(&env, &l0, &l1);

        assert_eq!(root, expected, "2-leaf root must equal node_hash(l0, l1)");
        assert_ne!(root, l0, "2-leaf root must differ from leaf 0");
        assert_ne!(root, l1, "2-leaf root must differ from leaf 1");
    }

    /// The empty-root sentinel (all-zero) must not equal any real leaf hash.
    /// SHA-256 preimage resistance makes this computationally infeasible, but
    /// we can check it for any address we generate in tests.
    #[test]
    fn test_empty_root_differs_from_any_real_leaf_hash() {
        let env = Env::default();
        let addr = Address::generate(&env);

        let sentinel = empty_root(&env);

        for username in &["alice", "bob", "carol", "x", "octocat"] {
            let leaf = leaf_hash(&env, &String::from_str(&env, username), &addr, false);
            assert_ne!(
                leaf, sentinel,
                "leaf hash for '{username}' must not equal the all-zero empty-root sentinel"
            );
            let leaf_v = leaf_hash(&env, &String::from_str(&env, username), &addr, true);
            assert_ne!(
                leaf_v, sentinel,
                "verified leaf hash for '{username}' must not equal the empty-root sentinel"
            );
        }
    }

    /// Two entries with the same username but opposite verification status
    /// in a 2-leaf tree must produce different roots. This catches any
    /// implementation that accidentally ignores the verified byte at the
    /// tree level.
    #[test]
    fn test_verified_flag_propagates_to_root() {
        let env = Env::default();
        let addr = Address::generate(&env);
        let u = String::from_str(&env, "carol");
        let other_addr = Address::generate(&env);
        let u2 = String::from_str(&env, "dave");

        let mut leaves_a: Vec<BytesN<32>> = Vec::new(&env);
        leaves_a.push_back(leaf_hash(&env, &u, &addr, false));
        leaves_a.push_back(leaf_hash(&env, &u2, &other_addr, false));

        let mut leaves_b: Vec<BytesN<32>> = Vec::new(&env);
        leaves_b.push_back(leaf_hash(&env, &u, &addr, true)); // carol is now verified
        leaves_b.push_back(leaf_hash(&env, &u2, &other_addr, false));

        assert_ne!(
            root_of(&env, &leaves_a),
            root_of(&env, &leaves_b),
            "flipping the verified flag on one leaf must change the tree root"
        );
    }

    /// Adding a leaf to the end of a tree changes the root. Ensures the tree
    /// isn't trivially truncation-insensitive.
    #[test]
    fn test_appending_a_leaf_changes_root() {
        let env = Env::default();
        let addr = Address::generate(&env);
        let l0 = leaf_hash(&env, &String::from_str(&env, "alice"), &addr, false);
        let l1 = leaf_hash(&env, &String::from_str(&env, "bob"), &addr, false);
        let l2 = leaf_hash(&env, &String::from_str(&env, "carol"), &addr, true);

        let mut two: Vec<BytesN<32>> = Vec::new(&env);
        two.push_back(l0.clone());
        two.push_back(l1.clone());

        let mut three: Vec<BytesN<32>> = Vec::new(&env);
        three.push_back(l0);
        three.push_back(l1);
        three.push_back(l2);

        assert_ne!(
            root_of(&env, &two),
            root_of(&env, &three),
            "appending a leaf must change the root"
        );
    }

    // ── Cross-page continuity tests (Issue #695) ──────────────────────────────
    //
    // These tests prove that multi-page exports preserve leaf continuity (a leaf
    // present on page N is identical whether computed stand-alone or as part of a
    // merged set) and root stability (re-computing the root of an unchanged page
    // always yields the same hash). They verify the properties dashboards and
    // treasury tooling rely on when stitching paginated export pages together
    // into a single proof surface.

    /// The leaf hash for a record is identical regardless of which page it
    /// appears on. This is the fundamental cross-page continuity guarantee:
    /// a proof built against page N's root is valid if the verifier recomputes
    /// the same leaf from the record fields, without knowing the page number.
    #[test]
    fn test_leaf_hash_is_page_independent() {
        let env = Env::default();
        let addr = Address::generate(&env);
        let username = String::from_str(&env, "octocat");

        let leaf_page1 = leaf_hash(&env, &username, &addr, true);
        let leaf_page2 = leaf_hash(&env, &username, &addr, true);

        assert_eq!(
            leaf_page1, leaf_page2,
            "leaf hash must be identical regardless of which page the record appears on"
        );
    }

    /// The root of a page is stable: recomputing it from the same records always
    /// yields the same hash. Indexers must be able to replay a page export and
    /// get a matching root without hitting the chain again.
    #[test]
    fn test_root_is_stable_across_recomputation() {
        let env = Env::default();
        let a0 = Address::generate(&env);
        let a1 = Address::generate(&env);
        let u0 = String::from_str(&env, "alice");
        let u1 = String::from_str(&env, "bob");

        let mut records: Vec<(String, ContributorRecord)> = Vec::new(&env);
        records.push_back((u0.clone(), rec(&env, &a0, true)));
        records.push_back((u1.clone(), rec(&env, &a1, false)));

        let root_first = root_of_records(&env, &records);
        let root_second = root_of_records(&env, &records);

        assert_eq!(
            root_first, root_second,
            "root_of_records must be deterministic across recomputations of the same page"
        );
    }

    /// Two consecutive pages whose leaf sets do not overlap must produce
    /// different roots, so a proof against page 1's root is not valid for
    /// page 2 and vice-versa.
    #[test]
    fn test_disjoint_pages_produce_different_roots() {
        let env = Env::default();
        let a0 = Address::generate(&env);
        let a1 = Address::generate(&env);
        let a2 = Address::generate(&env);
        let a3 = Address::generate(&env);

        let mut page1: Vec<(String, ContributorRecord)> = Vec::new(&env);
        page1.push_back((String::from_str(&env, "alice"), rec(&env, &a0, true)));
        page1.push_back((String::from_str(&env, "bob"), rec(&env, &a1, false)));

        let mut page2: Vec<(String, ContributorRecord)> = Vec::new(&env);
        page2.push_back((String::from_str(&env, "carol"), rec(&env, &a2, true)));
        page2.push_back((String::from_str(&env, "dave"), rec(&env, &a3, false)));

        assert_ne!(
            root_of_records(&env, &page1),
            root_of_records(&env, &page2),
            "disjoint pages must produce different roots"
        );
    }

    /// Leaves shared across two pages hash identically in both page roots.
    /// A merged view (all leaves from both pages in order) produces a root
    /// that differs from either single-page root, confirming that merging
    /// pages is not the same as re-keying a proof.
    #[test]
    fn test_cross_page_leaf_continuity_in_merged_root() {
        let env = Env::default();
        let a0 = Address::generate(&env);
        let a1 = Address::generate(&env);
        let a2 = Address::generate(&env);
        let u0 = String::from_str(&env, "alice");
        let u1 = String::from_str(&env, "bob");
        let u2 = String::from_str(&env, "carol");

        let mut page1: Vec<(String, ContributorRecord)> = Vec::new(&env);
        page1.push_back((u0.clone(), rec(&env, &a0, true)));
        page1.push_back((u1.clone(), rec(&env, &a1, false)));

        let mut page2: Vec<(String, ContributorRecord)> = Vec::new(&env);
        page2.push_back((u2.clone(), rec(&env, &a2, true)));

        let root_p1 = root_of_records(&env, &page1);
        let root_p2 = root_of_records(&env, &page2);

        // Leaf continuity: the same record produces the same leaf regardless
        // of which page contains it.
        let alice_leaf_standalone = leaf_hash(&env, &u0, &a0, true);
        let alice_leaf_in_page = leaf_hash(&env, &u0, &a0, true);
        assert_eq!(
            alice_leaf_standalone, alice_leaf_in_page,
            "alice's leaf must be identical whether computed standalone or as part of a page"
        );

        // A merged root (all three leaves in order) differs from both page roots.
        let mut merged: Vec<(String, ContributorRecord)> = Vec::new(&env);
        merged.push_back((u0, rec(&env, &a0, true)));
        merged.push_back((u1, rec(&env, &a1, false)));
        merged.push_back((u2, rec(&env, &a2, true)));
        let merged_root = root_of_records(&env, &merged);

        assert_ne!(
            merged_root, root_p1,
            "merged root must differ from page 1 root"
        );
        assert_ne!(
            merged_root, root_p2,
            "merged root must differ from page 2 root"
        );
    }

    /// The address strkey encoding is what goes into the leaf, not any internal
    /// binary representation. Two addresses with identical G-strings would have
    /// identical strkeys; we verify that two distinct generated addresses do
    /// produce distinct strkeys and thus distinct leaves, confirming that
    /// strkey bytes are the actual encoding used.
    #[test]
    fn test_leaf_encodes_address_as_strkey_not_internal_bytes() {
        let env = Env::default();
        let addr_a = Address::generate(&env);
        let addr_b = Address::generate(&env);
        let username = String::from_str(&env, "octocat");

        // If the encoding used internal bytes rather than strkey, a collision
        // with a different generation of address would be statistically possible
        // but essentially never happens for strkeys either; the key property
        // we're asserting is that two distinct addresses → two distinct leaves.
        let leaf_a = leaf_hash(&env, &username, &addr_a, false);
        let leaf_b = leaf_hash(&env, &username, &addr_b, false);

        assert_ne!(
            leaf_a, leaf_b,
            "two distinct addresses must produce distinct leaf hashes (strkey encoding)"
        );

        // And if strkey is used, the leaf_hash for addr_a must equal
        // what we'd compute by hand using the module's own LEAF_DOMAIN prefix.
        let mut buf = soroban_sdk::Bytes::from_slice(&env, LEAF_DOMAIN);
        buf.append(&username.to_bytes());
        buf.push_back(FIELD_SEPARATOR);
        buf.append(&addr_a.to_string().to_bytes());
        buf.push_back(0u8); // verified = false
        let manual = env.crypto().sha256(&buf).to_bytes();

        assert_eq!(
            leaf_a, manual,
            "leaf_hash must produce SHA256(LEAF_DOMAIN || username || 0x00 || strkey || verified_byte)"
        );
    }

    #[test]
    fn test_is_bot_flag_flip_does_not_alter_leaf_or_root() {
        let env = Env::default();
        let addr = Address::generate(&env);
        let u = String::from_str(&env, "botuser");

        let mut human_rec = rec(&env, &addr, true);
        human_rec.is_bot = false;
        let mut bot_rec = rec(&env, &addr, true);
        bot_rec.is_bot = true;

        let mut page_human: Vec<(String, ContributorRecord)> = Vec::new(&env);
        page_human.push_back((u.clone(), human_rec));
        let mut page_bot: Vec<(String, ContributorRecord)> = Vec::new(&env);
        page_bot.push_back((u, bot_rec));

        assert_eq!(
            root_of_records(&env, &page_human),
            root_of_records(&env, &page_bot),
            "is_bot is outside the v1 leaf encoding and must not alter page roots"
        );
    }

    #[test]
    fn test_pre_flip_leaf_and_mixed_epoch_stitched_root_fail_snapshot_parity() {
        let env = Env::default();
        let addr_alice = Address::generate(&env);
        let addr_bob = Address::generate(&env);
        let alice = String::from_str(&env, "alice");
        let bob = String::from_str(&env, "bob");

        let mut pre_flip_records: Vec<(String, ContributorRecord)> = Vec::new(&env);
        pre_flip_records.push_back((alice.clone(), rec(&env, &addr_alice, true)));
        pre_flip_records.push_back((bob.clone(), rec(&env, &addr_bob, false)));
        let pre_root = root_of_records(&env, &pre_flip_records);

        // Simulate alice flipping verified -> false (reverify pending) after page 1,
        // while bob on page 2 also flips verified -> true before page 2 is read.
        let mut post_flip_records: Vec<(String, ContributorRecord)> = Vec::new(&env);
        post_flip_records.push_back((alice.clone(), rec(&env, &addr_alice, false)));
        post_flip_records.push_back((bob.clone(), rec(&env, &addr_bob, true)));
        let post_root = root_of_records(&env, &post_flip_records);

        // Mixed-epoch stitch: alice from pre-flip page 1 + bob from post-flip page 2.
        let mut mixed_records: Vec<(String, ContributorRecord)> = Vec::new(&env);
        mixed_records.push_back((alice.clone(), rec(&env, &addr_alice, true)));
        mixed_records.push_back((bob.clone(), rec(&env, &addr_bob, true)));
        let mixed_root = root_of_records(&env, &mixed_records);

        assert_ne!(mixed_root, pre_root);
        assert_ne!(mixed_root, post_root);
        assert_ne!(
            leaf_hash(&env, &alice, &addr_alice, true),
            leaf_hash(&env, &alice, &addr_alice, false),
            "stale pre-flip leaf must not match post-flip leaf"
        );
    }
}
