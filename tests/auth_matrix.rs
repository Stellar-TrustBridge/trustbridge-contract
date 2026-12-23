//! CSV-driven authorization matrix (Issue #579).
//!
//! `tests/auth_matrix.csv` is the single source of truth for who may call each
//! public entrypoint. This driver reads it at compile time and, for every row,
//! deploys a fresh fixture, sets up the operation's preconditions, then invokes
//! the entrypoint with **only** the row's actor signing (`env.mock_auths`, not
//! `mock_all_auths`).
//!
//! # CSV columns
//!
//! | Column           | Meaning                                                    |
//! |------------------|------------------------------------------------------------|
//! | `operation`      | Contract entrypoint name, exactly as exported.             |
//! | `actor`          | `admin`, `second_admin`, `guardian`, `upgrader`, `verifier`, `revoker`, `user` (registrant of `octocat`), `random`, or `none` (no signer). |
//! | `expected_error` | Empty: the call must return `Ok`. Otherwise a `ContractError` variant name. |
//!
//! `NotAuthorized` also matches a host auth failure for entrypoints that call
//! `require_auth` on a fixed identity (e.g. the stored admin) rather than on a
//! `caller` argument. The driver confirms such a failure is auth-related by
//! replaying the row with every auth mocked and requiring that the host error
//! disappears.
//!
//! Every entrypoint whose body calls `require_auth` must have at least one
//! row (`every_auth_gated_entrypoint_has_a_matrix_row`); a new entrypoint
//! therefore needs a CSV row and a dispatcher arm in [`plan`] to pass.
//!
//! Every entrypoint documented as "Read-only; no auth required" must also
//! have a `<name>,random,` row expecting `Ok`, must not call `require_auth`,
//! and must succeed when replayed with no signer at all
//! (`every_read_only_entrypoint_has_a_random_ok_row`,
//! `read_only_entrypoints_succeed_with_no_signer`, Issue #1085). A read that
//! accidentally grows an auth requirement would break the Action and the
//! dashboard, which call reads with no signer.

#![cfg(test)]

use soroban_sdk::{
    symbol_short,
    testutils::{Address as _, Events as _, Ledger as _, MockAuth, MockAuthInvoke},
    vec,
    xdr::{ContractEventBody, ContractEventV0, ScVal},
    Address, Bytes, BytesN, Env, IntoVal, String, Symbol, TryFromVal, Val, Vec,
};
use trustbridge_contract::{
    ContractError, OracleProof, Role, TrustBridgeContract, TrustBridgeContractClient,
};

const MATRIX: &str = include_str!("auth_matrix.csv");
const LIB_SRC: &str = include_str!("../src/lib.rs");

/// Fixed registrant (contract-type, so `mock_auths` can sign for it) that the
/// oracle proof fixture below binds to.
const USER_STRKEY: &str = "CAZOJB42QBRQC44KFDMPWIKO5JBARJ3MBALJQU2T7M2WZUDZ2D3FUXZR";
/// Ed25519 key with seed `sha256("trustbridge-oracle-test-key-v1")` (same as
/// `src/oracle_proof.rs` tests).
const ORACLE_PUBKEY: [u8; 32] = [
    179, 58, 29, 50, 177, 220, 29, 101, 34, 2, 132, 169, 155, 83, 4, 194, 225, 186, 125, 165, 137,
    197, 121, 222, 196, 246, 147, 247, 102, 8, 90, 166,
];
/// Signature over `octocat:<USER_STRKEY>:0`.
const ORACLE_SIG: [u8; 64] = [
    119, 66, 42, 126, 119, 125, 225, 20, 230, 191, 213, 77, 251, 218, 203, 34, 10, 157, 179, 220,
    98, 214, 153, 200, 200, 174, 50, 27, 149, 203, 145, 63, 66, 235, 102, 208, 199, 126, 244, 182,
    206, 237, 117, 9, 78, 162, 99, 94, 177, 163, 60, 90, 109, 100, 224, 66, 183, 239, 92, 104, 59,
    116, 147, 0,
];

struct Row {
    line: usize,
    operation: std::string::String,
    actor: std::string::String,
    expected: Option<std::string::String>,
}

fn rows() -> std::vec::Vec<Row> {
    parse_rows(MATRIX)
}

fn parse_rows(csv: &str) -> std::vec::Vec<Row> {
    let mut lines = csv.lines().enumerate();
    let (_, header) = lines.next().expect("auth_matrix.csv is empty");
    assert_eq!(header.trim(), "operation,actor,expected_error");
    lines
        .filter(|(_, l)| !l.trim().is_empty())
        .map(|(i, l)| {
            let cols: std::vec::Vec<&str> = l.split(',').map(str::trim).collect();
            assert_eq!(
                cols.len(),
                3,
                "auth_matrix.csv line {}: expected 3 columns",
                i + 1
            );
            Row {
                line: i + 1,
                operation: cols[0].into(),
                actor: cols[1].into(),
                expected: (!cols[2].is_empty()).then(|| cols[2].into()),
            }
        })
        .collect()
}

struct Fixture {
    env: Env,
    contract_id: Address,
    admin: Address,
    second_admin: Address,
    guardian: Address,
    upgrader: Address,
    verifier: Address,
    revoker: Address,
    user: Address,
    random: Address,
}

impl Fixture {
    fn new() -> Self {
        let env = Env::default();
        env.ledger().set_timestamp(1_000);
        let contract_id = env.register(TrustBridgeContract, ());
        let fx = Fixture {
            admin: Address::generate(&env),
            second_admin: Address::generate(&env),
            guardian: Address::generate(&env),
            upgrader: Address::generate(&env),
            verifier: Address::generate(&env),
            revoker: Address::generate(&env),
            user: Address::from_str(&env, USER_STRKEY),
            random: Address::generate(&env),
            contract_id,
            env,
        };
        fx.setup(|env| {
            TrustBridgeContract::initialize(env.clone(), fx.admin.clone()).unwrap();
        });
        fx.setup(|env| {
            TrustBridgeContract::set_guardian(env.clone(), fx.guardian.clone()).unwrap()
        });
        for (who, role) in [
            (&fx.second_admin, Role::Admin),
            (&fx.upgrader, Role::Upgrader),
            (&fx.verifier, Role::Verifier),
            (&fx.revoker, Role::Revoker),
        ] {
            fx.setup(|env| TrustBridgeContract::set_role(env.clone(), who.clone(), role).unwrap());
        }
        fx.register("octocat", &fx.user);
        fx
    }

    /// Runs a precondition step with every auth mocked.
    fn setup<T>(&self, f: impl FnOnce(&Env) -> T) -> T {
        self.env.mock_all_auths();
        self.env.as_contract(&self.contract_id, || f(&self.env))
    }

    fn s(&self, v: &str) -> String {
        String::from_str(&self.env, v)
    }

    fn names(&self, v: &[&str]) -> Vec<String> {
        let mut out = Vec::new(&self.env);
        for n in v {
            out.push_back(self.s(n));
        }
        out
    }

    fn register(&self, name: &str, owner: &Address) {
        self.setup(|env| {
            TrustBridgeContract::register(env.clone(), self.s(name), owner.clone(), Vec::new(env))
                .unwrap()
        });
    }

    fn actor(&self, name: &str) -> Option<Address> {
        Some(match name {
            "admin" => self.admin.clone(),
            "second_admin" => self.second_admin.clone(),
            "guardian" => self.guardian.clone(),
            "upgrader" => self.upgrader.clone(),
            "verifier" => self.verifier.clone(),
            "revoker" => self.revoker.clone(),
            "user" => self.user.clone(),
            "random" => self.random.clone(),
            "none" => return None,
            other => panic!("unknown actor `{other}`"),
        })
    }

    fn hash(&self, b: u8) -> BytesN<32> {
        BytesN::from_array(&self.env, &[b; 32])
    }

    /// Uploads a minimal valid contract WASM so upgrade paths have a real
    /// executable to switch to.
    #[allow(deprecated)] // `protocol_version` is the only way to match the host.
    fn uploaded_wasm(&self) -> BytesN<32> {
        use soroban_sdk::xdr::{Limits, ScEnvMetaEntry, ScEnvMetaEntryInterfaceVersion, WriteXdr};
        let meta = ScEnvMetaEntry::ScEnvMetaKindInterfaceVersion(ScEnvMetaEntryInterfaceVersion {
            protocol: self.env.ledger().protocol_version(),
            pre_release: 0,
        })
        .to_xdr(Limits::none())
        .unwrap();
        let name = b"contractenvmetav0";
        let mut section = std::vec![name.len() as u8];
        section.extend_from_slice(name);
        section.extend_from_slice(&meta);
        let mut wasm = std::vec![0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, 0x00];
        assert!(
            section.len() < 0x80,
            "custom section must fit a 1-byte LEB128 size"
        );
        wasm.push(section.len() as u8);
        wasm.extend_from_slice(&section);
        self.env
            .deployer()
            .upload_contract_wasm(Bytes::from_slice(&self.env, &wasm))
    }
}

/// One planned invocation: the entrypoint, its arguments, an optional target
/// contract (defaults to the fixture), and any non-role co-signers the
/// entrypoint also requires (e.g. a sponsor or a rotation's new address).
struct Call {
    func: std::string::String,
    args: Vec<Val>,
    contract: Option<Address>,
    co_signers: std::vec::Vec<Address>,
}

fn call(func: &str, args: Vec<Val>) -> Call {
    Call {
        func: func.into(),
        args,
        contract: None,
        co_signers: std::vec::Vec::new(),
    }
}

/// Sets up `op`'s preconditions on `fx` and returns the invocation to test.
/// `caller` is the row's actor, passed wherever the entrypoint takes one.
#[allow(clippy::too_many_lines)]
fn plan(fx: &Fixture, op: &str, caller: &Address) -> Call {
    let env = &fx.env;
    let c = caller.clone();
    let octocat = fx.s("octocat");
    match op {
        "initialize" => {
            let fresh = env.register(TrustBridgeContract, ());
            Call {
                contract: Some(fresh),
                ..call(op, vec![env, fx.admin.into_val(env)])
            }
        }
        "register" => call(
            "register",
            vec![
                env,
                fx.s("newcomer").into_val(env),
                c.into_val(env),
                Vec::<Address>::new(env).into_val(env),
            ],
        ),
        "register_sponsored" => {
            let sponsor = Address::generate(env);
            Call {
                co_signers: std::vec![sponsor.clone()],
                ..call(
                    "register_sponsored",
                    vec![
                        env,
                        fx.s("newcomer").into_val(env),
                        c.into_val(env),
                        sponsor.into_val(env),
                    ],
                )
            }
        }
        "pause" => call("pause", vec![env, 1u32.into_val(env)]),
        "set_paused" => call(
            "set_paused",
            vec![env, true.into_val(env), 1u32.into_val(env)],
        ),
        "unpause" => {
            fx.setup(|e| TrustBridgeContract::pause(e.clone(), 1).unwrap());
            call("unpause", vec![env, 4u32.into_val(env)])
        }
        "emergency_pause" => call("emergency_pause", vec![env, c.into_val(env)]),
        "clear_emergency_pause" => {
            fx.setup(|e| {
                TrustBridgeContract::emergency_pause(e.clone(), fx.admin.clone()).unwrap()
            });
            call("clear_emergency_pause", vec![env])
        }
        "set_guardian" => call(
            "set_guardian",
            vec![env, Address::generate(env).into_val(env)],
        ),
        "remove_guardian" => call("remove_guardian", vec![env]),
        "set_role" => call(
            "set_role",
            vec![
                env,
                Address::generate(env).into_val(env),
                Role::Verifier.into_val(env),
            ],
        ),
        "set_role_with_expiry" => call(
            "set_role_with_expiry",
            vec![
                env,
                Address::generate(env).into_val(env),
                Role::Verifier.into_val(env),
                Some(10_000u64).into_val(env),
            ],
        ),
        "remove_role" => call("remove_role", vec![env, fx.verifier.into_val(env)]),
        "set_role_delay" => call("set_role_delay", vec![env, 60u64.into_val(env)]),
        "activate_role" | "cancel_role_grant" => {
            // Timelocked grant: queue it, then advance past the delay.
            let target = Address::generate(env);
            fx.setup(|e| TrustBridgeContract::set_role_delay(e.clone(), 60).unwrap());
            fx.setup(|e| {
                TrustBridgeContract::set_role(e.clone(), target.clone(), Role::Verifier).unwrap()
            });
            env.ledger().set_timestamp(env.ledger().timestamp() + 61);
            call(op, vec![env, target.into_val(env)])
        }
        "add_verifier" => call(
            "add_verifier",
            vec![
                env,
                Address::generate(env).into_val(env),
                10_000u64.into_val(env),
            ],
        ),
        "remove_verifier" => {
            let v = Address::generate(env);
            fx.setup(|e| TrustBridgeContract::add_verifier(e.clone(), v.clone(), 10_000).unwrap());
            call("remove_verifier", vec![env, v.into_val(env)])
        }
        "set_verify_limit" => call("set_verify_limit", vec![env, 5u32.into_val(env)]),
        "adopt_network_tag" => call("adopt_network_tag", vec![env]),
        "set_cooldown" => call("set_cooldown", vec![env, 60u64.into_val(env)]),
        "set_attestation_required" => call(
            "set_attestation_required",
            vec![env, c.into_val(env), true.into_val(env)],
        ),
        "get_attestation_required" => call("get_attestation_required", vec![env]),
        "get_attestation" => call("get_attestation", vec![env]),
        "get_staged" => call("get_staged", vec![env]),
        "set_audit_config" => call(
            "set_audit_config",
            vec![
                env,
                c.into_val(env),
                true.into_val(env),
                100u32.into_val(env),
                true.into_val(env),
            ],
        ),
        "attest_upgrade" => call(
            "attest_upgrade",
            vec![env, fx.hash(1).into_val(env), 10_000u64.into_val(env)],
        ),
        "clear_attestation" => {
            fx.setup(|e| {
                TrustBridgeContract::attest_upgrade(e.clone(), fx.hash(1), 10_000).unwrap()
            });
            call("clear_attestation", vec![env])
        }
        "set_provenance_digests" => {
            // Digests annotate the provenance an upgrade writes.
            let wasm = fx.uploaded_wasm();
            fx.setup(|e| TrustBridgeContract::upgrade(e.clone(), wasm).unwrap());
            // Swap the native test contract back in; storage is kept.
            env.register_at(&fx.contract_id, TrustBridgeContract, ());
            call(
                "set_provenance_digests",
                vec![
                    env,
                    Some(fx.hash(2)).into_val(env),
                    Some(fx.hash(3)).into_val(env),
                ],
            )
        }
        "upgrade" => call("upgrade", vec![env, fx.uploaded_wasm().into_val(env)]),
        "set_upgrade_threshold" => call(
            "set_upgrade_threshold",
            vec![env, c.into_val(env), 1u32.into_val(env)],
        ),
        "propose_multisig_upgrade" => call(
            "propose_multisig_upgrade",
            vec![
                env,
                c.into_val(env),
                fx.hash(1).into_val(env),
                0u64.into_val(env),
            ],
        ),
        "approve_upgrade" | "execute_upgrade" | "cancel_upgrade_proposal" => {
            // For approve, the proposer must differ from every tested actor so
            // the row exercises auth rather than duplicate-approval rejection.
            let proposer = if op == "approve_upgrade" {
                let p = Address::generate(env);
                fx.setup(|e| {
                    TrustBridgeContract::set_role(e.clone(), p.clone(), Role::Upgrader).unwrap()
                });
                p
            } else {
                fx.admin.clone()
            };
            let wasm = fx.uploaded_wasm();
            fx.setup(|e| {
                TrustBridgeContract::propose_multisig_upgrade(
                    e.clone(),
                    proposer.clone(),
                    wasm.clone(),
                    0,
                )
                .unwrap()
            });
            let id = fx
                .setup(|e| TrustBridgeContract::get_upgrade_proposal(e.clone()))
                .unwrap()
                .id;
            call(op, vec![env, c.into_val(env), id.into_val(env)])
        }
        "stage_wasm" => call(
            "stage_wasm",
            vec![env, c.into_val(env), fx.hash(1).into_val(env)],
        ),
        "clear_staged" => {
            fx.setup(|e| {
                TrustBridgeContract::stage_wasm(e.clone(), fx.admin.clone(), fx.hash(1)).unwrap()
            });
            call("clear_staged", vec![env, c.into_val(env)])
        }
        "config_verification" => call(
            "config_verification",
            vec![
                env,
                c.into_val(env),
                Symbol::new(env, "github").into_val(env),
                0u64.into_val(env),
                1u32.into_val(env),
            ],
        ),
        "migrate" => call("migrate", vec![env, (99u32, 0u32, 0u32).into_val(env)]),
        "extend_registry_ttl" => call(
            "extend_registry_ttl",
            vec![env, fx.names(&["octocat"]).into_val(env)],
        ),
        "batch_remove" => call(
            "batch_remove",
            vec![env, c.into_val(env), fx.names(&["octocat"]).into_val(env)],
        ),
        "remove" => call("remove", vec![env, c.into_val(env), octocat.into_val(env)]),
        "verify" => call("verify", vec![env, c.into_val(env), octocat.into_val(env)]),
        "batch_verify" => call(
            "batch_verify",
            vec![env, c.into_val(env), fx.names(&["octocat"]).into_val(env)],
        ),
        "revoke_verification" => {
            fx.setup(|e| {
                TrustBridgeContract::verify(e.clone(), fx.admin.clone(), octocat.clone()).unwrap()
            });
            call(
                "revoke_verification",
                vec![
                    env,
                    c.into_val(env),
                    octocat.into_val(env),
                    1u32.into_val(env),
                ],
            )
        }
        "set_bot_status" => call(
            "set_bot_status",
            vec![
                env,
                c.into_val(env),
                octocat.into_val(env),
                true.into_val(env),
            ],
        ),
        "get_bot_status"
        | "is_verification_active"
        | "get_verification_expiry"
        | "get_address"
        | "has_record"
        | "get_record_proof"
        | "get_pending_rotation"
        | "get_challenge"
        | "is_registration_in_cooldown"
        | "is_reserved" => call(op, vec![env, octocat.into_val(env)]),
        "get_address_if_verified" => {
            // A verified record so the read returns `Ok`, not `NotVerified`.
            fx.setup(|e| {
                TrustBridgeContract::verify(e.clone(), fx.admin.clone(), octocat.clone()).unwrap()
            });
            call(op, vec![env, octocat.into_val(env)])
        }
        "is_paused"
        | "is_attestation_required"
        | "is_emergency_paused"
        | "is_contract_paused"
        | "get_network_tag"
        | "get_audit_config"
        | "get_oracle_allowlist"
        | "get_verified_count"
        | "get_ever_verified_count"
        | "get_rotation_delay"
        | "get_pause_reason"
        | "get_stats"
        | "get_health"
        | "get_health_probes" => call(op, vec![env]),
        "get_role" | "get_role_expiry" => call(op, vec![env, fx.verifier.into_val(env)]),
        "has_role" => call(
            op,
            vec![env, fx.verifier.into_val(env), Role::Verifier.into_val(env)],
        ),
        "has_admin_role" => call(op, vec![env, c.into_val(env)]),
        "get_role_holders" => call(
            op,
            vec![env, 0u32.into_val(env), 10u32.into_val(env)],
        ),
        "merkle_leaf_hash" => call(
            op,
            vec![
                env,
                octocat.into_val(env),
                fx.user.into_val(env),
                true.into_val(env),
            ],
        ),
        "rename" => call(
            "rename",
            vec![
                env,
                c.into_val(env),
                octocat.into_val(env),
                fx.s("octocat2").into_val(env),
            ],
        ),
        "set_rotation_delay" => call("set_rotation_delay", vec![env, 100u64.into_val(env)]),
        "request_address_rotation" => {
            let new_address = Address::generate(env);
            Call {
                co_signers: std::vec![new_address.clone()],
                ..call(
                    "request_address_rotation",
                    vec![env, octocat.into_val(env), new_address.into_val(env)],
                )
            }
        }
        "execute_address_rotation" => {
            // `alice` rotates onto the actor's key; only the new key signs.
            let old = Address::generate(env);
            fx.register("alice", &old);
            fx.setup(|e| {
                TrustBridgeContract::request_address_rotation(e.clone(), fx.s("alice"), c.clone())
                    .unwrap()
            });
            call(
                "execute_address_rotation",
                vec![env, fx.s("alice").into_val(env)],
            )
        }
        "cancel_address_rotation" => {
            let new_address = Address::generate(env);
            fx.setup(|e| {
                TrustBridgeContract::request_address_rotation(
                    e.clone(),
                    octocat.clone(),
                    new_address.clone(),
                )
                .unwrap()
            });
            call(
                "cancel_address_rotation",
                vec![env, c.into_val(env), octocat.into_val(env)],
            )
        }
        "start_challenge" => call(
            "start_challenge",
            vec![env, c.into_val(env), octocat.into_val(env)],
        ),
        "cancel_challenge" | "complete_challenge" => {
            fx.setup(|e| {
                TrustBridgeContract::start_challenge(e.clone(), fx.admin.clone(), octocat.clone())
                    .unwrap()
            });
            if op == "complete_challenge" {
                env.ledger()
                    .set_timestamp(env.ledger().timestamp() + 172_801);
            }
            call(op, vec![env, c.into_val(env), octocat.into_val(env)])
        }
        "add_reserved" => call("add_reserved", vec![env, fx.s("reserved").into_val(env)]),
        "remove_reserved" => {
            fx.setup(|e| TrustBridgeContract::add_reserved(e.clone(), fx.s("reserved")).unwrap());
            call("remove_reserved", vec![env, fx.s("reserved").into_val(env)])
        }
        "propose_admin_transfer" => call(
            "propose_admin_transfer",
            vec![env, fx.second_admin.clone().into_val(env), 60u64.into_val(env)],
        ),
        "cancel_admin_transfer" => call("cancel_admin_transfer", vec![env]),
        "execute_admin_transfer" => call(
            "execute_admin_transfer",
            vec![env, c.into_val(env)],
        ),
        "get_admin_transfer" => call("get_admin_transfer", vec![env]),
        "get_reserved_list" => call("get_reserved_list", vec![env]),
        "compact_index" => call("compact_index", vec![env]),
        "repair_index" => call("repair_index", vec![env, false.into_val(env)]),
        "get_pending_reverify" => call(
            "get_pending_reverify",
            vec![env, 0u32.into_val(env), 10u32.into_val(env)],
        ),
        "get_registered_page" => call(
            "get_registered_page",
            vec![env, 0u32.into_val(env), 10u32.into_val(env)],
        ),
        "get_all_registered" => call("get_all_registered", vec![env]),
        "get_registered_paginated" | "export_attestation" => call(
            op,
            vec![
                env,
                Option::<BytesN<8>>::None.into_val(env),
                10u32.into_val(env),
            ],
        ),
        "set_batch_remove_threshold" => {
            call("set_batch_remove_threshold", vec![env, 3u32.into_val(env)])
        }
        "get_batch_remove_threshold" => call("get_batch_remove_threshold", vec![env]),
        "propose_batch_remove" => {
            fx.setup(|e| TrustBridgeContract::set_batch_remove_threshold(e.clone(), 1).unwrap());
            call(
                "propose_batch_remove",
                vec![env, c.into_val(env), fx.names(&["octocat"]).into_val(env)],
            )
        }
        "execute_batch_remove" | "cancel_batch_remove" | "get_pending_batch_remove" => {
            fx.setup(|e| TrustBridgeContract::set_batch_remove_threshold(e.clone(), 1).unwrap());
            fx.setup(|e| {
                TrustBridgeContract::propose_batch_remove(
                    e.clone(),
                    fx.admin.clone(),
                    fx.names(&["octocat"]),
                )
                .unwrap()
            });
            if op == "get_pending_batch_remove" {
                call(op, vec![env])
            } else {
                call(op, vec![env, c.into_val(env)])
            }
        }
        "set_oracle_allowlist" => {
            let mut keys = Vec::new(env);
            keys.push_back(BytesN::from_array(env, &ORACLE_PUBKEY));
            call("set_oracle_allowlist", vec![env, keys.into_val(env)])
        }
        "verify_with_oracle_proof" => {
            let mut keys = Vec::new(env);
            keys.push_back(BytesN::from_array(env, &ORACLE_PUBKEY));
            fx.setup(|e| TrustBridgeContract::set_oracle_allowlist(e.clone(), keys).unwrap());
            let message = std::format!("octocat:{USER_STRKEY}:0");
            let proof = OracleProof {
                oracle_pubkey: BytesN::from_array(env, &ORACLE_PUBKEY),
                message: Bytes::from_slice(env, message.as_bytes()),
                signature: BytesN::from_array(env, &ORACLE_SIG),
                expires_at: 0,
            };
            call(
                "verify_with_oracle_proof",
                vec![env, octocat.into_val(env), proof.into_val(env)],
            )
        }
        other => panic!("no dispatcher arm for operation `{other}`; add one to plan()"),
    }
}

#[derive(Debug)]
#[allow(dead_code)] // `Host` payload is read through `Debug` in failure reports.
enum Outcome {
    Ok,
    Contract(ContractError),
    Host(std::string::String),
}

fn invoke(fx: &Fixture, actor: Option<&Address>, call: &Call, mock_all: bool) -> Outcome {
    let env = &fx.env;
    let contract = call
        .contract
        .clone()
        .unwrap_or_else(|| fx.contract_id.clone());
    let invoke = MockAuthInvoke {
        contract: &contract,
        fn_name: &call.func,
        args: call.args.clone(),
        sub_invokes: &[],
    };
    if mock_all {
        env.mock_all_auths();
    } else {
        let signers: std::vec::Vec<&Address> =
            actor.into_iter().chain(call.co_signers.iter()).collect();
        let auths: std::vec::Vec<MockAuth> = signers
            .into_iter()
            .map(|address| MockAuth {
                address,
                invoke: &invoke,
            })
            .collect();
        env.mock_auths(&auths);
    }
    let res = env.try_invoke_contract::<Val, ContractError>(
        &contract,
        &Symbol::new(env, &call.func),
        call.args.clone(),
    );
    match res {
        Ok(_) => Outcome::Ok,
        Err(Ok(e)) => Outcome::Contract(e),
        Err(Err(e)) => Outcome::Host(std::format!("{e:?}")),
    }
}

fn run_row(row: &Row, mock_all: bool) -> Outcome {
    let fx = Fixture::new();
    let actor = fx.actor(&row.actor);
    let caller = actor.clone().unwrap_or_else(|| fx.random.clone());
    let call = plan(&fx, &row.operation, &caller);
    invoke(&fx, actor.as_ref(), &call, mock_all)
}

#[test]
fn auth_matrix_csv_rows_all_pass() {
    let rows = rows();
    // Rows are independent (fresh `Env` each), so spread them across threads.
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let failures: std::vec::Vec<std::string::String> = std::thread::scope(|s| {
        rows.chunks(rows.len().div_ceil(threads))
            .map(|chunk| {
                s.spawn(move || {
                    chunk
                        .iter()
                        .filter_map(check_row)
                        .collect::<std::vec::Vec<_>>()
                })
            })
            .collect::<std::vec::Vec<_>>()
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect()
    });
    assert!(
        failures.is_empty(),
        "{} of {} auth matrix rows failed:\n{}",
        failures.len(),
        rows.len(),
        failures.join("\n")
    );
}

#[test]
fn get_pending_reverify_page_is_public_and_lists_flagged_names() {
    let fx = Fixture::new();
    let env = &fx.env;
    // Set the flag directly so the read is exercised with a non-empty page.
    env.as_contract(&fx.contract_id, || {
        env.storage()
            .persistent()
            .set(&(symbol_short!("pend_rev"), fx.s("octocat")), &true);
    });
    let page = env
        .as_contract(&fx.contract_id, || {
            TrustBridgeContract::get_pending_reverify(env.clone(), 0, 10)
        })
        .unwrap();
    assert!(
        page.iter().any(|name| name == fx.s("octocat")),
        "public page must include the flagged username"
    );
}

#[test]
fn get_pending_reverify_rejects_oversized_limit_without_auth() {
    let env = Env::default();
    let id = env.register(TrustBridgeContract, ());
    env.as_contract(&id, || {
        TrustBridgeContract::initialize(env.clone(), Address::generate(&env)).unwrap();
    });
    let result = env.as_contract(&id, || {
        TrustBridgeContract::get_pending_reverify(env.clone(), 0, 101)
    });
    assert!(matches!(result, Err(ContractError::InvalidBatchSize)));
}

#[test]
fn get_pending_reverify_fails_closed_when_uninitialized() {
    let env = Env::default();
    let id = env.register(TrustBridgeContract, ());
    let result = env.as_contract(&id, || {
        TrustBridgeContract::get_pending_reverify(env.clone(), 0, 10)
    });
    assert!(matches!(result, Err(ContractError::NotInitialized)));
}

/// Runs one row; returns a failure line citing the CSV line on mismatch or panic.
fn check_row(row: &Row) -> Option<std::string::String> {
    let result = std::panic::catch_unwind(|| {
        let got = run_row(row, false);
        let ok = match (&row.expected, &got) {
            (None, Outcome::Ok) => true,
            (Some(want), Outcome::Contract(e)) => std::format!("{e:?}") == *want,
            // A fixed-identity `require_auth` fails in the host, not with a
            // `ContractError`; prove it is auth by replaying with all auths.
            (Some(want), Outcome::Host(_)) if want == "NotAuthorized" => {
                !matches!(run_row(row, true), Outcome::Host(_))
            }
            _ => false,
        };
        (!ok).then(|| std::format!("got {got:?}"))
    });
    let detail = match result {
        Ok(None) => return None,
        Ok(Some(detail)) => detail,
        Err(panic) => std::format!(
            "panicked: {}",
            panic
                .downcast_ref::<std::string::String>()
                .map(std::string::String::as_str)
                .or_else(|| panic.downcast_ref::<&str>().copied())
                .unwrap_or("<non-string panic>")
        ),
    };
    Some(std::format!(
        "auth_matrix.csv line {}: {} as {} expected {} but {}",
        row.line,
        row.operation,
        row.actor,
        row.expected.as_deref().unwrap_or("Ok"),
        detail
    ))
}

/// The `#[contractimpl]` block of `src`, up to the first `#[cfg(test)]` module.
fn contractimpl_body(src: &str) -> &str {
    let start = src
        .find("#[contractimpl]\nimpl TrustBridgeContract {")
        .expect("contractimpl block not found");
    let body = &src[start..];
    &body[..body.find("\n#[cfg(test)]").unwrap_or(body.len())]
}

/// Guard: every entrypoint whose body calls `require_auth` needs a CSV row.
#[test]
fn every_auth_gated_entrypoint_has_a_matrix_row() {
    let body = contractimpl_body(LIB_SRC);
    let covered: std::collections::BTreeSet<std::string::String> =
        rows().into_iter().map(|r| r.operation).collect();
    let missing: std::vec::Vec<&str> = body
        .split("\n    pub fn ")
        .skip(1)
        .filter(|f| f.contains("require_auth"))
        .map(|f| f.split('(').next().unwrap())
        .filter(|name| !covered.contains(*name))
        .collect();
    assert!(
        missing.is_empty(),
        "auth-gated entrypoints missing from tests/auth_matrix.csv: {missing:?}"
    );
}

// ── Read-only entrypoints need no auth (Issue #1085) ────────────────────────
//
// The Action and the dashboard call every public read with no signer. A read
// that grows a `require_auth` by accident would break payouts across every
// org without failing any mutating-path test, so the guard below ties each
// entrypoint documented as "Read-only; no auth required" to a CSV row proving
// a `random` address calls it successfully, and the no-signer replay proves
// the call needs no auth at all.

/// One public entrypoint documented as read-only with no auth.
struct ReadOnlyEntrypoint {
    name: std::string::String,
    /// Whether the function body itself calls `require_auth`.
    calls_require_auth: bool,
}

/// Entrypoints in `src`'s `#[contractimpl]` block whose doc comment says
/// "Read-only; no auth required" (`;` or `,` after "Read-only", any case,
/// wrapped across doc lines or not).
fn read_only_entrypoints(src: &str) -> std::vec::Vec<ReadOnlyEntrypoint> {
    let body = contractimpl_body(src);
    let lines: std::vec::Vec<&str> = body.lines().collect();
    let mut out = std::vec::Vec::new();
    let mut doc = std::string::String::new();
    for (i, line) in lines.iter().enumerate() {
        if let Some(text) = line.strip_prefix("    ///") {
            doc.push(' ');
            doc.push_str(text.trim());
            continue;
        }
        if line.starts_with("    #[") {
            continue;
        }
        if let Some(rest) = line.strip_prefix("    pub fn ") {
            let doc_lc = doc.to_lowercase();
            if doc_lc.contains("read-only; no auth required")
                || doc_lc.contains("read-only, no auth required")
            {
                let name = rest
                    .split(|c: char| c == '(' || c == '<')
                    .next()
                    .unwrap()
                    .trim()
                    .into();
                // The body ends at the first line closing at fn indentation.
                let fn_body: std::vec::Vec<&str> = lines[i..]
                    .iter()
                    .take_while(|l| **l != "    }")
                    .copied()
                    .collect();
                out.push(ReadOnlyEntrypoint {
                    name,
                    calls_require_auth: fn_body.iter().any(|l| l.contains("require_auth")),
                });
            }
        }
        doc.clear();
    }
    out
}

/// Read-only entrypoints in `src` with no `<name>,random,` (expected `Ok`) row.
fn read_only_entrypoints_missing_random_row(
    src: &str,
    rows: &[Row],
) -> std::vec::Vec<std::string::String> {
    read_only_entrypoints(src)
        .into_iter()
        .map(|e| e.name)
        .filter(|name| {
            !rows
                .iter()
                .any(|r| r.operation == *name && r.actor == "random" && r.expected.is_none())
        })
        .collect()
}

/// Read-only entrypoints in `src` whose body calls `require_auth` anyway.
fn read_only_entrypoints_calling_require_auth(src: &str) -> std::vec::Vec<std::string::String> {
    read_only_entrypoints(src)
        .into_iter()
        .filter(|e| e.calls_require_auth)
        .map(|e| e.name)
        .collect()
}

/// Guard: every entrypoint documented as "Read-only; no auth required" has a
/// `random` row expecting `Ok`, and none of them calls `require_auth`.
#[test]
fn every_read_only_entrypoint_has_a_random_ok_row() {
    let found = read_only_entrypoints(LIB_SRC);
    assert!(
        found.len() >= 20,
        "read-only doc scan found only {} entrypoints; did the doc phrase change?",
        found.len()
    );
    let missing = read_only_entrypoints_missing_random_row(LIB_SRC, &rows());
    assert!(
        missing.is_empty(),
        "read-only entrypoints missing a `<name>,random,` row in tests/auth_matrix.csv: {missing:?}"
    );
    let gated = read_only_entrypoints_calling_require_auth(LIB_SRC);
    assert!(
        gated.is_empty(),
        "entrypoints documented as \"Read-only; no auth required\" call require_auth: {gated:?}"
    );
}

/// Replays every read-only entrypoint with **no** signer at all
/// (`mock_auths(&[])`): a `random` row passing could still hide a
/// `caller.require_auth()` on an address argument, this cannot.
#[test]
fn read_only_entrypoints_succeed_with_no_signer() {
    let failures: std::vec::Vec<std::string::String> = read_only_entrypoints(LIB_SRC)
        .into_iter()
        .filter_map(|e| {
            let row = Row {
                line: 0,
                operation: e.name,
                actor: "none".into(),
                expected: None,
            };
            let got = std::panic::catch_unwind(|| run_row(&row, false));
            match got {
                Ok(Outcome::Ok) => None,
                Ok(other) => Some(std::format!("{} with no signer: got {other:?}", row.operation)),
                Err(_) => Some(std::format!("{} with no signer: panicked", row.operation)),
            }
        })
        .collect();
    assert!(
        failures.is_empty(),
        "read-only entrypoints must not require auth:\n{}",
        failures.join("\n")
    );
}

/// Synthetic contract source for the guard's own failure-path tests.
const READ_ONLY_FIXTURE_SRC: &str = "#[contractimpl]\nimpl TrustBridgeContract {
    /// Widget count.
    ///
    /// Read-only; no auth required.
    #[must_use]
    pub fn get_widgets(env: Env) -> u32 {
        0
    }

    /// Gadget page.
    ///
    /// Read-only, no auth required, and available while paused.
    pub fn get_gadgets(env: Env, offset: u32) -> u32 {
        let admin = get_admin(&env);
        admin.require_auth();
        offset
    }

    /// Sets widgets. Admin-only.
    pub fn set_widgets(env: Env) {
        get_admin(&env).require_auth();
    }
}
";

#[test]
fn read_only_guard_accepts_random_ok_rows() {
    let rows = parse_rows(
        "operation,actor,expected_error\nget_widgets,random,\nget_gadgets,random,\n",
    );
    let names: std::vec::Vec<std::string::String> = read_only_entrypoints(READ_ONLY_FIXTURE_SRC)
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(names, ["get_widgets", "get_gadgets"]);
    assert!(read_only_entrypoints_missing_random_row(READ_ONLY_FIXTURE_SRC, &rows).is_empty());
}

/// Failure path 1: a documented read with no row at all is reported.
#[test]
fn read_only_guard_reports_entrypoint_without_row() {
    let rows = parse_rows("operation,actor,expected_error\nget_widgets,random,\n");
    assert_eq!(
        read_only_entrypoints_missing_random_row(READ_ONLY_FIXTURE_SRC, &rows),
        ["get_gadgets"]
    );
}

/// Failure path 2: a row that expects an error, or that only signs as a
/// privileged actor, does not prove a random caller can read.
#[test]
fn read_only_guard_rejects_error_or_privileged_rows() {
    let rows = parse_rows(
        "operation,actor,expected_error\n\
         get_widgets,random,NotAuthorized\n\
         get_gadgets,admin,\n",
    );
    assert_eq!(
        read_only_entrypoints_missing_random_row(READ_ONLY_FIXTURE_SRC, &rows),
        ["get_widgets", "get_gadgets"]
    );
}

/// Failure path 3: a documented read whose body calls `require_auth` is
/// reported even before the runtime rows execute.
#[test]
fn read_only_guard_reports_require_auth_in_documented_read() {
    assert_eq!(
        read_only_entrypoints_calling_require_auth(READ_ONLY_FIXTURE_SRC),
        ["get_gadgets"]
    );
}

#[test]
fn test_admin_transfer_proposal_overwrites_and_cancel_is_idempotent() {
    let fx = Fixture::new();
    fx.setup(|env| {
        TrustBridgeContract::propose_admin_transfer(
            env.clone(),
            fx.second_admin.clone(),
            60,
        )
        .unwrap();
        let first = TrustBridgeContract::get_admin_transfer(env.clone()).unwrap();
        assert_eq!(first.new_admin, fx.second_admin);

        TrustBridgeContract::propose_admin_transfer(
            env.clone(),
            fx.upgrader.clone(),
            120,
        )
        .unwrap();
        let overwritten = TrustBridgeContract::get_admin_transfer(env.clone()).unwrap();
        assert_eq!(overwritten.new_admin, fx.upgrader);
        assert_eq!(overwritten.executable_at, 1_120);

        TrustBridgeContract::cancel_admin_transfer(env.clone()).unwrap();
        assert!(TrustBridgeContract::get_admin_transfer(env.clone()).is_none());
        TrustBridgeContract::cancel_admin_transfer(env.clone()).unwrap();
        assert!(TrustBridgeContract::get_admin_transfer(env.clone()).is_none());
    });
}

#[test]
fn test_admin_transfer_wrong_candidate_is_not_authorized() {
    let fx = Fixture::new();
    fx.setup(|env| {
        TrustBridgeContract::propose_admin_transfer(
            env.clone(),
            fx.second_admin.clone(),
            60,
        )
        .unwrap();
    });

    fx.env.mock_all_auths();
    fx.env.as_contract(&fx.contract_id, || {
        assert_eq!(
            TrustBridgeContract::execute_admin_transfer(fx.env.clone(), fx.random.clone()),
            Err(ContractError::NotAuthorized)
        );
    });
}

// ── has_admin_role / execute_admin_transfer through the contract client ─────
//
// Issue #1081: after a completed hand-over the previous admin must lose every
// admin-only capability (key-compromise recovery path). These tests drive the
// generated `TrustBridgeContractClient` and reuse the matrix `Fixture`,
// `plan` and `invoke` helpers instead of duplicating setup.

/// Delay used for every proposal below; the fixture clock starts at 1_000.
const TRANSFER_DELAY: u64 = 60;

/// Entrypoints gated on the stored admin (`get_admin(..).require_auth()` or
/// `is_admin_caller`). Each one has an `admin` row expecting `Ok` and a
/// `random` row expecting `NotAuthorized` in `tests/auth_matrix.csv`, and a
/// `plan` arm that does not hard-code `fx.admin` as an argument.
const ADMIN_ONLY_OPS: &[&str] = &[
    "pause",
    "unpause",
    "emergency_pause",
    "set_guardian",
    "remove_guardian",
    "set_role",
    "set_role_delay",
    "set_role_with_expiry",
    "add_verifier",
    "remove_verifier",
    "add_reserved",
    "get_reserved_list",
    "propose_admin_transfer",
    "cancel_admin_transfer",
    "set_verify_limit",
    "set_audit_config",
    "set_bot_status",
    "set_attestation_required",
    "set_batch_remove_threshold",
    "set_provenance_digests",
    "get_all_registered",
    "get_registered_page",
    "repair_index",
];

fn client(fx: &Fixture) -> TrustBridgeContractClient<'_> {
    TrustBridgeContractClient::new(&fx.env, &fx.contract_id)
}

/// Proposes `new_admin` as the current admin (all auths mocked).
fn propose_transfer(fx: &Fixture, new_admin: &Address) {
    fx.env.mock_all_auths();
    client(fx).propose_admin_transfer(new_admin, &TRANSFER_DELAY);
}

/// Moves the ledger clock past the proposal delay.
fn elapse_transfer_delay(fx: &Fixture) {
    let now = fx.env.ledger().timestamp();
    fx.env.ledger().set_timestamp(now + TRANSFER_DELAY);
}

/// Runs a full propose → delay → execute hand-over to a fresh address and
/// returns it. Execution is signed by the candidate only.
fn complete_transfer(fx: &Fixture) -> Address {
    let new_admin = Address::generate(&fx.env);
    propose_transfer(fx, &new_admin);
    elapse_transfer_delay(fx);
    fx.env.mock_all_auths();
    client(fx).execute_admin_transfer(&new_admin);
    new_admin
}

fn to_scval(env: &Env, v: Val) -> ScVal {
    ScVal::try_from_val(env, &v).unwrap()
}

/// `AdminTransferExecutedEvent`s published by the fixture contract in the
/// last invocation.
fn executed_events(fx: &Fixture) -> std::vec::Vec<ContractEventV0> {
    let name = to_scval(
        &fx.env,
        Symbol::new(&fx.env, "admin_transfer_executed_event").to_val(),
    );
    let filtered = fx.env.events().all().filter_by_contract(&fx.contract_id);
    filtered
        .events()
        .iter()
        .filter_map(|e| {
            let ContractEventBody::V0(v0) = &e.body;
            (v0.topics.first() == Some(&name)).then(|| v0.clone())
        })
        .collect()
}

/// Reads one field out of an event's map-encoded data payload.
fn event_field(env: &Env, event: &ContractEventV0, field: &str) -> Option<ScVal> {
    let key = to_scval(env, Symbol::new(env, field).to_val());
    let ScVal::Map(Some(map)) = &event.data else {
        panic!("event data is not a map: {:?}", event.data);
    };
    map.0.iter().find(|e| e.key == key).map(|e| e.val.clone())
}

/// Happy path: `has_admin_role` follows the stored admin across a completed
/// transfer, roles move with it, and exactly one executed event is emitted.
#[test]
fn test_has_admin_role_before_and_after_completed_transfer() {
    let fx = Fixture::new();
    let c = client(&fx);
    let old_admin = fx.admin.clone();
    let new_admin = Address::generate(&fx.env);

    // Before: only the stored admin is the admin. A `Role::Admin` holder
    // (`second_admin`) is not, and neither is the future candidate.
    assert!(c.has_admin_role(&old_admin));
    assert!(!c.has_admin_role(&new_admin));
    assert!(!c.has_admin_role(&fx.second_admin));
    assert!(!c.has_admin_role(&fx.random));

    // A pending proposal changes nothing until it is executed.
    propose_transfer(&fx, &new_admin);
    assert!(c.has_admin_role(&old_admin));
    assert!(!c.has_admin_role(&new_admin));
    let pending = c.get_admin_transfer().expect("proposal must be stored");
    assert_eq!(pending.new_admin, new_admin);
    assert_eq!(pending.proposed_by, old_admin);
    assert_eq!(pending.executable_at, 1_000 + TRANSFER_DELAY);

    elapse_transfer_delay(&fx);
    fx.env.mock_auths(&[MockAuth {
        address: &new_admin,
        invoke: &MockAuthInvoke {
            contract: &fx.contract_id,
            fn_name: "execute_admin_transfer",
            args: vec![&fx.env, new_admin.into_val(&fx.env)],
            sub_invokes: &[],
        },
    }]);
    c.execute_admin_transfer(&new_admin);

    // Exactly one executed event: topic = new admin, data = previous admin.
    let events = executed_events(&fx);
    assert_eq!(events.len(), 1, "expected one AdminTransferExecutedEvent");
    let event = &events[0];
    assert_eq!(
        event.topics.get(1),
        Some(&to_scval(&fx.env, new_admin.into_val(&fx.env)))
    );
    assert_eq!(
        event_field(&fx.env, event, "previous_admin"),
        Some(to_scval(&fx.env, old_admin.into_val(&fx.env)))
    );
    assert_eq!(
        event_field(&fx.env, event, "timestamp"),
        Some(to_scval(&fx.env, (1_000 + TRANSFER_DELAY).into_val(&fx.env)))
    );

    // After: the candidate is the only admin and the proposal is consumed.
    assert!(!c.has_admin_role(&old_admin));
    assert!(c.has_admin_role(&new_admin));
    assert!(c.get_admin_transfer().is_none());
    assert!(!c.has_role(&old_admin, &Role::Admin));
    assert_eq!(c.get_role(&new_admin), Some(Role::Admin));

    // Replaying the execution is refused: the proposal no longer exists.
    fx.env.mock_all_auths();
    assert_eq!(
        c.try_execute_admin_transfer(&new_admin),
        Err(Ok(ContractError::NoPendingAdminTransfer))
    );
    assert!(c.has_admin_role(&new_admin));
}

/// The previous admin loses every admin-only capability once the transfer is
/// executed, while the new admin gains each of them. Each operation runs on a
/// fresh fixture so its preconditions come from the matrix `plan`.
#[test]
fn test_previous_admin_loses_every_admin_only_capability_after_transfer() {
    let rows = rows();
    for op in ADMIN_ONLY_OPS {
        assert!(
            rows.iter()
                .any(|r| r.operation == *op && r.actor == "admin" && r.expected.is_none()),
            "`{op}` has no `admin,` Ok row in auth_matrix.csv"
        );
        assert!(
            rows.iter().any(|r| r.operation == *op
                && r.actor == "random"
                && r.expected.as_deref() == Some("NotAuthorized")),
            "`{op}` has no `random,NotAuthorized` row in auth_matrix.csv"
        );

        // Old admin, signing alone, is refused after the hand-over.
        let fx = Fixture::new();
        let old_admin = fx.admin.clone();
        complete_transfer(&fx);
        let call = plan(&fx, op, &old_admin);
        let outcome = invoke(&fx, Some(&old_admin), &call, false);
        assert!(
            !matches!(outcome, Outcome::Ok),
            "`{op}`: previous admin still succeeds after execute_admin_transfer"
        );
        assert!(!client(&fx).has_admin_role(&old_admin));

        // Positive control: the new admin, signing alone, succeeds — so the
        // refusal above is about identity, not a broken call.
        let fx = Fixture::new();
        let new_admin = complete_transfer(&fx);
        let call = plan(&fx, op, &new_admin);
        let outcome = invoke(&fx, Some(&new_admin), &call, false);
        assert!(
            matches!(outcome, Outcome::Ok),
            "`{op}`: new admin refused after execute_admin_transfer: {outcome:?}"
        );
    }
}

/// Failure path: executing before any proposal exists returns
/// `NoPendingAdminTransfer` and leaves the admin unchanged.
#[test]
fn test_execute_admin_transfer_without_proposal_is_refused() {
    let fx = Fixture::new();
    let c = client(&fx);
    let candidate = Address::generate(&fx.env);

    fx.env.mock_all_auths();
    assert_eq!(
        c.try_execute_admin_transfer(&candidate),
        Err(Ok(ContractError::NoPendingAdminTransfer))
    );
    assert!(executed_events(&fx).is_empty());
    assert!(c.has_admin_role(&fx.admin));
    assert!(!c.has_admin_role(&candidate));

    // A cancelled proposal is equivalent to none at all.
    propose_transfer(&fx, &candidate);
    fx.env.mock_all_auths();
    c.cancel_admin_transfer();
    elapse_transfer_delay(&fx);
    fx.env.mock_all_auths();
    assert_eq!(
        c.try_execute_admin_transfer(&candidate),
        Err(Ok(ContractError::NoPendingAdminTransfer))
    );
    assert!(c.has_admin_role(&fx.admin));
    assert!(!c.has_admin_role(&candidate));
}

/// Failure path: anyone other than the proposed candidate — a random
/// address, another `Role::Admin` holder, or the current admin itself — is
/// refused with `NotAuthorized`, and the proposal survives for the candidate.
#[test]
fn test_execute_admin_transfer_by_wrong_address_is_refused() {
    let fx = Fixture::new();
    let c = client(&fx);
    let candidate = Address::generate(&fx.env);
    propose_transfer(&fx, &candidate);
    elapse_transfer_delay(&fx);

    for wrong in [&fx.random, &fx.second_admin, &fx.admin] {
        fx.env.mock_all_auths();
        assert_eq!(
            c.try_execute_admin_transfer(wrong),
            Err(Ok(ContractError::NotAuthorized))
        );
        assert!(executed_events(&fx).is_empty());
        assert!(c.has_admin_role(&fx.admin));
        assert!(!c.has_admin_role(&candidate));
        assert_eq!(c.get_admin_transfer().unwrap().new_admin, candidate);
    }

    // The genuine candidate can still complete the hand-over.
    fx.env.mock_all_auths();
    c.execute_admin_transfer(&candidate);
    assert!(c.has_admin_role(&candidate));
    assert!(!c.has_admin_role(&fx.admin));
}

/// Failure path: the candidate cannot execute before `executable_at`; at the
/// exact boundary execution succeeds.
#[test]
fn test_execute_admin_transfer_before_delay_is_refused() {
    let fx = Fixture::new();
    let c = client(&fx);
    let candidate = Address::generate(&fx.env);
    propose_transfer(&fx, &candidate);

    fx.env.ledger().set_timestamp(1_000 + TRANSFER_DELAY - 1);
    fx.env.mock_all_auths();
    assert_eq!(
        c.try_execute_admin_transfer(&candidate),
        Err(Ok(ContractError::AdminTransferDelayActive))
    );
    assert!(executed_events(&fx).is_empty());
    assert!(c.has_admin_role(&fx.admin));
    assert!(c.get_admin_transfer().is_some());

    fx.env.ledger().set_timestamp(1_000 + TRANSFER_DELAY);
    fx.env.mock_all_auths();
    c.execute_admin_transfer(&candidate);
    assert!(c.has_admin_role(&candidate));
    assert_eq!(executed_events(&fx).len(), 1);
}

/// Failure path: execution signed by someone other than `caller` is a host
/// auth failure, not a silent success; the admin is unchanged.
#[test]
fn test_execute_admin_transfer_requires_candidate_signature() {
    let fx = Fixture::new();
    let c = client(&fx);
    let candidate = Address::generate(&fx.env);
    propose_transfer(&fx, &candidate);
    elapse_transfer_delay(&fx);

    // Only the outgoing admin signs; the candidate does not.
    let call = call(
        "execute_admin_transfer",
        vec![&fx.env, candidate.into_val(&fx.env)],
    );
    let outcome = invoke(&fx, Some(&fx.admin), &call, false);
    assert!(
        matches!(outcome, Outcome::Host(_)),
        "unsigned execute must fail auth, got {outcome:?}"
    );
    assert!(c.has_admin_role(&fx.admin));
    assert!(!c.has_admin_role(&candidate));
    assert!(c.get_admin_transfer().is_some());
}
