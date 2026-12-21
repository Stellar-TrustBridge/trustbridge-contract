//! Generate XDR fixtures for TypeScript differential testing.
//!
//! This test creates golden XDR outputs from contract invocations and events
//! that TypeScript clients can decode to verify bindings correctness.
//!
//! Run with:
//!   cargo test generate_xdr_fixtures -- --ignored --nocapture
//!
//! Then copy each printed block into the corresponding file under
//! `ts-differential-tests/fixtures/`.  The Makefile target `xdr-fixtures`
//! does this automatically:
//!   make xdr-fixtures
//!
//! # Fixtures produced
//!
//! | Fixture name                     | What it tests                        |
//! |----------------------------------|--------------------------------------|
//! | `get_address_octocat`            | `ContributorRecord` XDR decode       |
//! | `batch_remove_proposed_event`    | `BatchRemoveProposedEvent` XDR decode|
//! | `batch_remove_executed_event`    | `BatchRemoveExecutedEvent` XDR decode|
//! | `batch_remove_cancelled_event`   | `BatchRemoveCancelledEvent` XDR decode|
//! | `admin_transfer_proposed_event`  | `AdminTransferProposedEvent` XDR decode|
//! | `admin_transfer_cancelled_event` | `AdminTransferCancelledEvent` XDR decode|
//! | `admin_transfer_executed_event`  | `AdminTransferExecutedEvent` XDR decode|
//! | `rotation_{requested,executed,cancelled}_event` | Address rotation events, exact values (#1069) |
//! | `role_grant_{pending,cancelled}_event` | Pending role grant events, exact values (#1070) |
//! | `challenge_{started,cancelled,completed}_event` | Challenge events, exact values (#1071) |
//! | `wasm_staged_event`, `staged_wasm_cleared_event`, `upgrade_attested_event`, `attestation_cleared_event`, `oracle_allowlist_rotated_event`, `audit_config_changed_event` | Staged WASM / attestation / oracle / audit config events, exact values (#1072) |
//!
//! Each fixture is a base64-encoded XDR `ScVal` (the value half of a contract
//! event or return value) paired with a `.meta` JSON sidecar that records the
//! expected decoded field values for the TypeScript assertions.

#![cfg(test)]

use soroban_sdk::{
    testutils::{Address as _, Events as _},
    Address, Env, String, Symbol, TryFromVal, Vec,
};
use trustbridge_contract::{Role, TrustBridgeContract};

fn s(env: &Env, text: &str) -> String {
    String::from_str(env, text)
}

/// Find the data ScVal for an event whose first topic matches `symbol_name`.
/// Returns the base64-encoded XDR of the event value.
fn find_event_xdr(env: &Env, contract_id: &Address, symbol_name: &str) -> soroban_sdk::Bytes {
    use soroban_sdk::xdr::{ContractEventBody, Limits, ScVal, WriteXdr};
    let target = ScVal::try_from_val(env, &Symbol::new(env, symbol_name).to_val()).unwrap();
    for event in env.events().all().filter_by_contract(contract_id).events() {
        let ContractEventBody::V0(v0) = &event.body;
        if v0.topics.first() == Some(&target) {
            // Serialize the event data ScVal to XDR bytes.
            let raw = v0.data.to_xdr(Limits::none()).unwrap();
            return soroban_sdk::Bytes::from_slice(env, &raw);
        }
    }
    panic!("event '{symbol_name}' not found in event log");
}

/// Print a fixture block in the format the Makefile and README expect.
fn print_fixture(name: &str, xdr_bytes: &soroban_sdk::Bytes, meta_json: &str) {
    // Convert XDR bytes to base64.  soroban_sdk::Bytes implements
    // IntoIterator so we collect to a std::vec::Vec<u8> and encode.
    let raw: std::vec::Vec<u8> = xdr_bytes.iter().collect();
    let b64 = base64_encode(&raw);

    println!();
    println!("=== FIXTURE: {name} ===");
    println!("--- {name}.xdr ---");
    println!("{b64}");
    println!("--- {name}.meta.json ---");
    println!("{meta_json}");
    println!("=== END FIXTURE: {name} ===");
}

/// Minimal base64 encoder (no external dep, works in #[no_std] test harness).
fn base64_encode(input: &[u8]) -> std::string::String {
    const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = std::string::String::new();
    let mut i = 0;
    while i < input.len() {
        let b0 = input[i] as u32;
        let b1 = if i + 1 < input.len() {
            input[i + 1] as u32
        } else {
            0
        };
        let b2 = if i + 2 < input.len() {
            input[i + 2] as u32
        } else {
            0
        };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(CHARS[((n >> 18) & 0x3F) as usize] as char);
        out.push(CHARS[((n >> 12) & 0x3F) as usize] as char);
        if i + 1 < input.len() {
            out.push(CHARS[((n >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if i + 2 < input.len() {
            out.push(CHARS[(n & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        i += 3;
    }
    out
}

// ---------------------------------------------------------------------------
// Fixture 1: ContributorRecord — get_address("octocat")
// ---------------------------------------------------------------------------

#[test]
#[ignore]
fn generate_xdr_fixtures() {
    let env = Env::default();
    let admin = Address::generate(&env);
    let user = Address::generate(&env);
    let contract_id = env.register(TrustBridgeContract, ());

    env.as_contract(&contract_id, || {
        TrustBridgeContract::initialize(env.clone(), admin.clone()).unwrap();
    });

    let username = s(&env, "octocat");
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::register(env.clone(), username.clone(), user.clone(), Vec::new(&env))
            .unwrap();
    });

    env.as_contract(&contract_id, || {
        let record = TrustBridgeContract::get_address(env.clone(), username.clone())
            .expect("record should exist");

        let xdr_bytes = soroban_sdk::xdr::ToXdr::to_xdr(record.clone(), &env);
        let raw: std::vec::Vec<u8> = xdr_bytes.iter().collect();
        let b64 = base64_encode(&raw);
        let addr_str = record.stellar_address.to_string();

        println!();
        println!("=== FIXTURE: get_address_octocat ===");
        println!("--- get_address_octocat.xdr ---");
        println!("{b64}");
        println!("--- get_address_octocat.address ---");
        println!("{addr_str}");
        println!("=== END FIXTURE: get_address_octocat ===");
    });

    // ---------------------------------------------------------------------------
    // Fixtures 2–4: BatchRemove events
    // ---------------------------------------------------------------------------
    //
    // We need a second admin (Role::Admin) so we can exercise the dual-control
    // flow end to end.  The events are captured after each contract call and
    // serialized to XDR.

    let second = Address::generate(&env);
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::set_role(env.clone(), second.clone(), Role::Admin).unwrap();
    });

    // Register 4 users so the batch is above the threshold.
    env.mock_all_auths();
    let mut names = Vec::new(&env);
    env.as_contract(&contract_id, || {
        for i in 0u32..4 {
            let name = s(&env, &std::format!("batchuser{i:02}"));
            TrustBridgeContract::register(
                env.clone(),
                name.clone(),
                Address::generate(&env),
                Vec::new(&env),
            )
            .unwrap();
            names.push_back(name);
        }
        TrustBridgeContract::set_batch_remove_threshold(env.clone(), 3).unwrap();
    });

    // ── Fixture 2: BatchRemoveProposedEvent ──────────────────────────────────

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::propose_batch_remove(env.clone(), admin.clone(), names.clone())
            .unwrap();
    });

    let proposed_event_xdr = find_event_xdr(&env, &contract_id, "batch_remove_proposed_event");
    let proposed_by_str = admin.to_string();
    print_fixture(
        "batch_remove_proposed_event",
        &proposed_event_xdr,
        &std::format!(
            r#"{{"event_kind":"batch_remove_proposed","proposed_by":"{proposed_by_str}","count":4}}"#
        ),
    );

    // ── Fixture 3: BatchRemoveExecutedEvent ──────────────────────────────────

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::execute_batch_remove(env.clone(), second.clone()).unwrap();
    });

    let executed_event_xdr = find_event_xdr(&env, &contract_id, "batch_remove_executed_event");
    let executed_by_str = second.to_string();
    print_fixture(
        "batch_remove_executed_event",
        &executed_event_xdr,
        &std::format!(
            r#"{{"event_kind":"batch_remove_executed","executed_by":"{executed_by_str}","proposed_by":"{proposed_by_str}","count":4,"successful":4}}"#
        ),
    );

    // Re-register the users so we can produce a cancel fixture next.
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        for i in 0u32..4 {
            let name = s(&env, &std::format!("batchuser{i:02}"));
            TrustBridgeContract::register(
                env.clone(),
                name.clone(),
                Address::generate(&env),
                Vec::new(&env),
            )
            .unwrap();
        }
        TrustBridgeContract::propose_batch_remove(env.clone(), admin.clone(), names.clone())
            .unwrap();
    });

    // ── Fixture 4: BatchRemoveCancelledEvent ─────────────────────────────────

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::cancel_batch_remove(env.clone(), admin.clone()).unwrap();
    });

    let cancelled_event_xdr = find_event_xdr(&env, &contract_id, "batch_remove_cancelled_event");
    print_fixture(
        "batch_remove_cancelled_event",
        &cancelled_event_xdr,
        &std::format!(
            r#"{{"event_kind":"batch_remove_cancelled","cancelled_by":"{proposed_by_str}","proposed_by":"{proposed_by_str}"}}"#
        ),
    );

    // Issue #599: emitted event payload fixtures. These are deterministic
    // synthetic host events (not transactions or upgrade execution).
    // This avoids invoking update_current_contract_wasm in a fixture test.
    let hash = soroban_sdk::BytesN::from_array(&env, &[0xAB; 32]);
    env.as_contract(&contract_id, || {
        use trustbridge_contract::{
            EventDomain, RoleGrantedEvent, RoleRevokedEvent, UpgradeApprovedEvent,
            UpgradeProposalCancelledEvent, UpgradeProposalExecutedEvent, UpgradeProposedEvent,
            UpgradedEvent,
        };
        let domain = EventDomain::new(&env, (1, 1, 0));
        UpgradedEvent {
            new_wasm_hash: hash.clone(),
            version: (1, 1, 0),
            timestamp: 1_700_000_000,
            domain: domain.clone(),
        }
        .publish(&env);
        RoleGrantedEvent {
            address: user.clone(),
            role: 1,
            admin: admin.clone(),
            timestamp: 1_700_000_001,
            domain: domain.clone(),
        }
        .publish(&env);
        RoleRevokedEvent {
            address: user.clone(),
            admin: admin.clone(),
            timestamp: 1_700_000_002,
            domain,
        }
        .publish(&env);
        UpgradeProposedEvent {
            proposal_id: 7,
            proposed_by: admin.clone(),
            wasm_hash: hash.clone(),
            executable_at: 1_700_000_100,
            timestamp: 1_700_000_003,
        }
        .publish(&env);
        UpgradeApprovedEvent {
            proposal_id: 7,
            approved_by: second.clone(),
            approval_count: 2,
            timestamp: 1_700_000_004,
        }
        .publish(&env);
        UpgradeProposalExecutedEvent {
            proposal_id: 7,
            executed_by: admin.clone(),
            wasm_hash: hash.clone(),
            approval_count: 2,
            timestamp: 1_700_000_005,
        }
        .publish(&env);
        UpgradeProposalCancelledEvent {
            proposal_id: 8,
            cancelled_by: admin.clone(),
            wasm_hash: hash,
            timestamp: 1_700_000_006,
        }
        .publish(&env);
    });

    // Issue #1065: admin transfer lifecycle event payload fixtures.
    env.as_contract(&contract_id, || {
        use trustbridge_contract::{
            AdminTransferCancelledEvent, AdminTransferExecutedEvent, AdminTransferProposedEvent,
        };
        AdminTransferProposedEvent {
            new_admin: second.clone(),
            proposed_by: admin.clone(),
            executable_at: 1_700_000_200,
            timestamp: 1_700_000_010,
        }
        .publish(&env);
        AdminTransferCancelledEvent {
            cancelled_by: admin.clone(),
            timestamp: 1_700_000_011,
        }
        .publish(&env);
        AdminTransferExecutedEvent {
            new_admin: second.clone(),
            previous_admin: admin.clone(),
            timestamp: 1_700_000_012,
        }
        .publish(&env);
    });

    for (name, kind, timestamp) in [
        ("admin_transfer_proposed_event", "admin_transfer_proposed", 1_700_000_010u64),
        ("admin_transfer_cancelled_event", "admin_transfer_cancelled", 1_700_000_011),
        ("admin_transfer_executed_event", "admin_transfer_executed", 1_700_000_012),
        ("upgraded_event", "upgraded", 1_700_000_000u64),
        ("role_granted_event", "role_granted", 1_700_000_001),
        ("role_revoked_event", "role_revoked", 1_700_000_002),
        ("upgrade_proposed_event", "upgrade_proposed", 1_700_000_003),
        ("upgrade_approved_event", "upgrade_approved", 1_700_000_004),
        (
            "upgrade_proposal_executed_event",
            "upgrade_proposal_executed",
            1_700_000_005,
        ),
        (
            "upgrade_proposal_cancelled_event",
            "upgrade_proposal_cancelled",
            1_700_000_006,
        ),
    ] {
        let payload = find_event_xdr(&env, &contract_id, name);
        print_fixture(
            name,
            &payload,
            &std::format!(
                r#"{{"fixture_version":1,"event_kind":"{kind}","ledger_hint":1000042,"timestamp":{timestamp}}}"#
            ),
        );
    }

    // Issue #1068: pause, emergency and guardian lifecycle event payloads.
    // Deterministic synthetic host events, same pattern as Issue #599 above.
    env.as_contract(&contract_id, || {
        use trustbridge_contract::{
            EmergencyClearedEvent, EmergencyPausedEvent, EventDomain, GuardianChangedEvent,
            PausedEvent, UnpausedEvent,
        };
        let domain = EventDomain::new(&env, (1, 1, 0));
        PausedEvent {
            admin: admin.clone(),
            timestamp: 1_700_000_010,
            reason_code: 1,
            domain: domain.clone(),
        }
        .publish(&env);
        UnpausedEvent {
            admin: admin.clone(),
            timestamp: 1_700_000_011,
            reason_code: 4,
            domain: domain.clone(),
        }
        .publish(&env);
        EmergencyPausedEvent {
            admin: admin.clone(),
            timestamp: 1_700_000_012,
            reason_code: 99,
            domain: domain.clone(),
        }
        .publish(&env);
        EmergencyClearedEvent {
            admin: admin.clone(),
            timestamp: 1_700_000_013,
            domain,
        }
        .publish(&env);
        GuardianChangedEvent {
            guardian: Some(second.clone()),
            admin: admin.clone(),
            timestamp: 1_700_000_014,
        }
        .publish(&env);
    });

    for (name, kind, timestamp) in [
        ("paused_event", "paused", 1_700_000_010u64),
        ("unpaused_event", "unpaused", 1_700_000_011),
        ("emergency_paused_event", "emergency_paused", 1_700_000_012),
        ("emergency_cleared_event", "emergency_cleared", 1_700_000_013),
        ("guardian_changed_event", "guardian_changed", 1_700_000_014),
    ] {
        let payload = find_event_xdr(&env, &contract_id, name);
        print_fixture(
            name,
            &payload,
            &std::format!(
                r#"{{"fixture_version":1,"event_kind":"{kind}","ledger_hint":1000042,"timestamp":{timestamp}}}"#
            ),
        );
    }

    // Issue #1067: verification and bot-status event payloads.
    // Deterministic synthetic host events, same pattern as Issue #599 above.
    env.as_contract(&contract_id, || {
        use trustbridge_contract::{
            BotStatusChangedEvent, EventDomain, VerificationConfiguredEvent,
            VerificationRevokedEvent, VerifiedEvent,
        };
        let domain = EventDomain::new(&env, (1, 1, 0));
        VerifiedEvent {
            github_username: s(&env, "octocat"),
            stellar_address: user.clone(),
            timestamp: 1_700_000_020,
            domain: domain.clone(),
        }
        .publish(&env);
        VerificationRevokedEvent {
            github_username: s(&env, "octocat"),
            stellar_address: user.clone(),
            timestamp: 1_700_000_021,
            reason_code: 2,
            domain: domain.clone(),
        }
        .publish(&env);
        VerificationConfiguredEvent {
            admin: admin.clone(),
            attestation: Symbol::new(&env, "github"),
            expires_in: 2_592_000,
            threshold: 2,
            timestamp: 1_700_000_022,
        }
        .publish(&env);
        BotStatusChangedEvent {
            github_username: s(&env, "octocat"),
            is_bot: true,
            actor: admin.clone(),
            timestamp: 1_700_000_023,
            domain,
        }
        .publish(&env);
    });

    for (name, kind, timestamp) in [
        ("verified_event", "verified", 1_700_000_020u64),
        ("verification_revoked_event", "verification_revoked", 1_700_000_021),
        ("verification_configured_event", "verification_configured", 1_700_000_022),
        ("bot_status_changed_event", "bot_status_changed", 1_700_000_023),
    ] {
        let payload = find_event_xdr(&env, &contract_id, name);
        print_fixture(
            name,
            &payload,
            &std::format!(
                r#"{{"fixture_version":1,"event_kind":"{kind}","ledger_hint":1000042,"timestamp":{timestamp}}}"#
            ),
        );
    }

    // Issue #1066: registration lifecycle event payloads.
    // Deterministic synthetic host events, same pattern as Issue #599 above.
    env.as_contract(&contract_id, || {
        use trustbridge_contract::{EventDomain, RegisteredEvent, RemovedEvent, RenamedEvent};
        let domain = EventDomain::new(&env, (1, 1, 0));
        RegisteredEvent {
            github_username: s(&env, "octocat"),
            stellar_address: user.clone(),
            timestamp: 1_700_000_030,
            sponsor: Some(second.clone()),
            domain: domain.clone(),
        }
        .publish(&env);
        RemovedEvent {
            github_username: s(&env, "octocat"),
            stellar_address: user.clone(),
            timestamp: 1_700_000_031,
            domain: domain.clone(),
        }
        .publish(&env);
        RenamedEvent {
            old_username: s(&env, "octocat"),
            new_username: s(&env, "octocat-renamed"),
            stellar_address: user.clone(),
            verification_cleared: true,
            timestamp: 1_700_000_032,
        }
        .publish(&env);
    });

    for (name, kind, timestamp) in [
        ("registered_event", "registered", 1_700_000_030u64),
        ("removed_event", "removed", 1_700_000_031),
        ("renamed_event", "renamed", 1_700_000_032),
    ] {
        let payload = find_event_xdr(&env, &contract_id, name);
        print_fixture(
            name,
            &payload,
            &std::format!(
                r#"{{"fixture_version":1,"event_kind":"{kind}","ledger_hint":1000042,"timestamp":{timestamp}}}"#
            ),
        );
    }

    // Issues #1069, #1070, #1071, #1072: address rotation, pending role grant,
    // challenge, staged WASM, attestation, oracle allowlist and audit config
    // event payloads. Deterministic synthetic host events, same pattern as
    // Issue #599 above. Unlike the earlier envelopes, each `.meta.json` also
    // carries a `fields` object with the exact decoded value of every data
    // (non-`#[topic]`) field, so the TypeScript test can compare values and
    // not only XDR types.
    let staged_hash = soroban_sdk::BytesN::from_array(&env, &[0xCD; 32]);
    env.as_contract(&contract_id, || {
        use trustbridge_contract::{
            AttestationClearedEvent, AuditConfigChangedEvent, ChallengeCancelledEvent,
            ChallengeCompletedEvent, ChallengeStartedEvent, EventDomain,
            OracleAllowlistRotatedEvent, RoleGrantCancelledEvent, RoleGrantPendingEvent,
            RotationCancelledEvent, RotationExecutedEvent, RotationRequestedEvent,
            StagedWasmClearedEvent, UpgradeAttestedEvent, WasmStagedEvent,
        };
        let domain = EventDomain::new(&env, (1, 1, 0));
        // #1069: address rotation lifecycle.
        RotationRequestedEvent {
            github_username: s(&env, "octocat"),
            current_address: user.clone(),
            new_address: second.clone(),
            executable_at: 1_700_086_440,
            timestamp: 1_700_000_040,
        }
        .publish(&env);
        RotationExecutedEvent {
            github_username: s(&env, "octocat"),
            old_address: user.clone(),
            new_address: second.clone(),
            timestamp: 1_700_000_041,
        }
        .publish(&env);
        RotationCancelledEvent {
            github_username: s(&env, "octocat"),
            cancelled_by: user.clone(),
            timestamp: 1_700_000_042,
        }
        .publish(&env);
        // #1070: pending role grant lifecycle.
        RoleGrantPendingEvent {
            address: user.clone(),
            role: 2,
            admin: admin.clone(),
            activate_at: 1_700_172_843,
            timestamp: 1_700_000_043,
        }
        .publish(&env);
        RoleGrantCancelledEvent {
            address: user.clone(),
            admin: admin.clone(),
            timestamp: 1_700_000_044,
        }
        .publish(&env);
        // #1071: challenge lifecycle.
        ChallengeStartedEvent {
            github_username: s(&env, "octocat"),
            challenged_by: admin.clone(),
            resolve_after: 1_700_604_845,
            timestamp: 1_700_000_045,
            domain: domain.clone(),
        }
        .publish(&env);
        ChallengeCancelledEvent {
            github_username: s(&env, "octocat"),
            cancelled_by: admin.clone(),
            timestamp: 1_700_000_046,
            domain: domain.clone(),
        }
        .publish(&env);
        ChallengeCompletedEvent {
            github_username: s(&env, "octocat"),
            completed_by: second.clone(),
            timestamp: 1_700_000_047,
            domain,
        }
        .publish(&env);
        // #1072: staged WASM, attestation, oracle allowlist and audit config.
        WasmStagedEvent {
            wasm_hash: staged_hash.clone(),
            staged_by: admin.clone(),
            timestamp: 1_700_000_048,
        }
        .publish(&env);
        StagedWasmClearedEvent {
            wasm_hash: staged_hash.clone(),
            cleared_by: second.clone(),
            timestamp: 1_700_000_049,
        }
        .publish(&env);
        UpgradeAttestedEvent {
            wasm_hash: staged_hash.clone(),
            expires_at: 1_700_003_650,
            timestamp: 1_700_000_050,
        }
        .publish(&env);
        AttestationClearedEvent {
            wasm_hash: staged_hash.clone(),
            expires_at: 1_700_003_650,
            timestamp: 1_700_000_051,
        }
        .publish(&env);
        OracleAllowlistRotatedEvent {
            admin: admin.clone(),
            previous_count: 2,
            new_count: 3,
            timestamp: 1_700_000_052,
        }
        .publish(&env);
        AuditConfigChangedEvent {
            admin: admin.clone(),
            enabled: true,
            max_events: 500,
            log_unauthorized: true,
            timestamp: 1_700_000_053,
        }
        .publish(&env);
    });

    let hex = |bytes: &[u8]| -> std::string::String {
        bytes.iter().map(|b| std::format!("{b:02x}")).collect()
    };
    let admin_str = admin.to_string();
    let user_str = user.to_string();
    let second_str = second.to_string();
    let contract_str = contract_id.to_string();
    let network_hex = hex(&env.ledger().network_id().to_array());
    let domain_json = std::format!(
        r#"{{"contract_id":"{contract_str}","contract_version":[1,1,0],"domain_version":1,"network_id":"{network_hex}"}}"#
    );
    let exact_fixtures: [(&str, &str, u64, std::string::String); 14] = [
        (
            "rotation_requested_event",
            "rotation_requested",
            1_700_000_040,
            std::format!(
                r#"{{"current_address":"{user_str}","executable_at":1700086440,"new_address":"{second_str}","timestamp":1700000040}}"#
            ),
        ),
        (
            "rotation_executed_event",
            "rotation_executed",
            1_700_000_041,
            std::format!(
                r#"{{"new_address":"{second_str}","old_address":"{user_str}","timestamp":1700000041}}"#
            ),
        ),
        (
            "rotation_cancelled_event",
            "rotation_cancelled",
            1_700_000_042,
            std::format!(r#"{{"cancelled_by":"{user_str}","timestamp":1700000042}}"#),
        ),
        (
            "role_grant_pending_event",
            "role_grant_pending",
            1_700_000_043,
            std::format!(
                r#"{{"activate_at":1700172843,"admin":"{admin_str}","role":2,"timestamp":1700000043}}"#
            ),
        ),
        (
            "role_grant_cancelled_event",
            "role_grant_cancelled",
            1_700_000_044,
            std::format!(r#"{{"admin":"{admin_str}","timestamp":1700000044}}"#),
        ),
        (
            "challenge_started_event",
            "challenge_started",
            1_700_000_045,
            std::format!(
                r#"{{"challenged_by":"{admin_str}","domain":{domain_json},"resolve_after":1700604845,"timestamp":1700000045}}"#
            ),
        ),
        (
            "challenge_cancelled_event",
            "challenge_cancelled",
            1_700_000_046,
            std::format!(
                r#"{{"cancelled_by":"{admin_str}","domain":{domain_json},"timestamp":1700000046}}"#
            ),
        ),
        (
            "challenge_completed_event",
            "challenge_completed",
            1_700_000_047,
            std::format!(
                r#"{{"completed_by":"{second_str}","domain":{domain_json},"timestamp":1700000047}}"#
            ),
        ),
        (
            "wasm_staged_event",
            "wasm_staged",
            1_700_000_048,
            std::format!(r#"{{"staged_by":"{admin_str}","timestamp":1700000048}}"#),
        ),
        (
            "staged_wasm_cleared_event",
            "staged_wasm_cleared",
            1_700_000_049,
            std::format!(r#"{{"cleared_by":"{second_str}","timestamp":1700000049}}"#),
        ),
        (
            "upgrade_attested_event",
            "upgrade_attested",
            1_700_000_050,
            std::format!(r#"{{"expires_at":1700003650,"timestamp":1700000050}}"#),
        ),
        (
            "attestation_cleared_event",
            "attestation_cleared",
            1_700_000_051,
            std::format!(r#"{{"expires_at":1700003650,"timestamp":1700000051}}"#),
        ),
        (
            "oracle_allowlist_rotated_event",
            "oracle_allowlist_rotated",
            1_700_000_052,
            std::format!(r#"{{"new_count":3,"previous_count":2,"timestamp":1700000052}}"#),
        ),
        (
            "audit_config_changed_event",
            "audit_config_changed",
            1_700_000_053,
            std::format!(
                r#"{{"enabled":true,"log_unauthorized":true,"max_events":500,"timestamp":1700000053}}"#
            ),
        ),
    ];

    for (name, kind, timestamp, fields) in exact_fixtures {
        let payload = find_event_xdr(&env, &contract_id, name);
        print_fixture(
            name,
            &payload,
            &std::format!(
                r#"{{"fixture_version":1,"event_kind":"{kind}","ledger_hint":1000042,"timestamp":{timestamp},"fields":{fields}}}"#
            ),
        );
    }

    println!();
    println!(
        "Paste each block above into the corresponding file under ts-differential-tests/fixtures/"
    );
    println!("Or run: make xdr-fixtures");
}
