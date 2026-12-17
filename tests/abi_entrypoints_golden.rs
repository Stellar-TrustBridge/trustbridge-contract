//! Golden snapshot of public contract entrypoints (Issue #631).
//!
//! Compares the sorted `(name, arity)` list extracted from `docs/abi.json`
//! against `tests/testdata/abi/public_entrypoints.golden.json`. Error-enum
//! changes stay in `tests/contract_error_codes.rs` / `abi/contract_error_codes.golden`.
//!
//! Refresh after an intentional public interface change:
//!   python3 scripts/generate_abi_json.py --update-entrypoints-golden
//!
//! Module-split guidance (Issue #771): after moving code between src/ modules,
//! only entrypoints re-exported by `src/lib.rs` belong in `docs/abi.json` and
//! this golden. `pub(crate)` helpers are module-internal and must never be
//! promoted to public contract functions. See docs/ABI.md and
//! docs/CONTRIBUTING.md for the refresh checklist.

const ABI_JSON: &str = include_str!("../docs/abi.json");
const GOLDEN: &str = include_str!("testdata/abi/public_entrypoints.golden.json");

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Entrypoint {
    name: String,
    arity: u32,
}

fn arity_from_signature(signature: &str) -> u32 {
    let start = signature.find('(').expect("signature has '('");
    let mut depth = 0i32;
    let mut end = None;
    for (i, ch) in signature[start..].char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    end = Some(start + i);
                    break;
                }
            }
            _ => {}
        }
    }
    let end = end.expect("matching ')'");
    let inner = signature[start + 1..end].trim();
    if inner.is_empty() {
        return 0;
    }
    let mut depth = 0i32;
    let mut parts = 1u32;
    for ch in inner.chars() {
        match ch {
            '<' | '(' | '[' => depth += 1,
            '>' | ')' | ']' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => parts += 1,
            _ => {}
        }
    }
    parts
}

fn is_public_entrypoint(name: &str) -> bool {
    let lowered = name.to_ascii_lowercase();
    if name.starts_with('_') || name.contains("::") || lowered.starts_with("pub(crate)") {
        // Module-qualified / pub(crate) helper names are internal to src/
        // modules after the module split, not public ABI entrypoints.
        return false;
    }
    if lowered.starts_with("test") || lowered.ends_with("_test") || lowered.contains("_test_") {
        return false;
    }
    true
}

fn extract_functions(abi_json: &str) -> Vec<(String, String)> {
    let marker = "\"functions\":";
    let start = abi_json.find(marker).expect("functions array") + marker.len();
    let rest = abi_json[start..].trim_start();
    let arr_start = rest.find('[').expect("[");
    let mut depth = 0i32;
    let mut end = arr_start;
    for (i, ch) in rest[arr_start..].char_indices() {
        match ch {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    end = arr_start + i;
                    break;
                }
            }
            _ => {}
        }
    }
    let array = &rest[arr_start + 1..end];
    let mut out = Vec::new();
    for chunk in array.split('{') {
        let name = json_string_field(chunk, "name");
        let signature = json_string_field(chunk, "signature");
        if let (Some(name), Some(signature)) = (name, signature) {
            out.push((name, signature));
        }
    }
    out
}

fn json_string_field(object: &str, field: &str) -> Option<String> {
    let key = format!("\"{field}\"");
    let idx = object.find(&key)?;
    let after = object[idx + key.len()..].trim_start();
    let after = after.strip_prefix(':')?.trim_start();
    let after = after.strip_prefix('"')?;
    let mut escaped = false;
    let mut value = String::new();
    for ch in after.chars() {
        if escaped {
            value.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == '"' {
            return Some(value);
        }
        value.push(ch);
    }
    None
}

fn public_entrypoints_from_abi(abi_json: &str) -> Vec<Entrypoint> {
    let mut items: Vec<Entrypoint> = extract_functions(abi_json)
        .into_iter()
        .filter(|(name, _)| is_public_entrypoint(name))
        .map(|(name, signature)| Entrypoint {
            arity: arity_from_signature(&signature),
            name,
        })
        .collect();
    items.sort();
    items
}

fn parse_golden(golden: &str) -> Vec<Entrypoint> {
    let marker = "\"entrypoints\":";
    let start = golden.find(marker).expect("entrypoints array") + marker.len();
    let rest = golden[start..].trim_start();
    let arr_start = rest.find('[').expect("[");
    let mut depth = 0i32;
    let mut end = arr_start;
    for (i, ch) in rest[arr_start..].char_indices() {
        match ch {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    end = arr_start + i;
                    break;
                }
            }
            _ => {}
        }
    }
    let array = &rest[arr_start + 1..end];
    let mut items = Vec::new();
    for chunk in array.split('{') {
        let name = json_string_field(chunk, "name");
        let arity = chunk.find("\"arity\"").and_then(|i| {
            chunk[i..]
                .split(':')
                .nth(1)
                .and_then(|s| s.trim().split(|c: char| !c.is_ascii_digit()).next())
                .and_then(|n| n.parse().ok())
        });
        if let (Some(name), Some(arity)) = (name, arity) {
            items.push(Entrypoint { name, arity });
        }
    }
    items.sort();
    items
}

#[test]
fn current_abi_matches_golden_entrypoint_snapshot() {
    let from_abi = public_entrypoints_from_abi(ABI_JSON);
    let from_golden = parse_golden(GOLDEN);
    assert_eq!(
        from_abi, from_golden,
        "public entrypoint list drifted. If this is intentional, run \
         python3 scripts/generate_abi_json.py --update-entrypoints-golden"
    );
}

#[test]
fn removed_entrypoint_is_detected() {
    let mut items = public_entrypoints_from_abi(ABI_JSON);
    assert!(
        items.len() > 1,
        "fixture ABI must list more than one function"
    );
    items.pop();
    assert_ne!(items, parse_golden(GOLDEN));
}

#[test]
fn renamed_entrypoint_is_detected() {
    let mut items = public_entrypoints_from_abi(ABI_JSON);
    items[0].name = format!("{}__renamed", items[0].name);
    items.sort();
    assert_ne!(items, parse_golden(GOLDEN));
}

#[test]
fn arity_mismatch_is_detected() {
    let mut items = public_entrypoints_from_abi(ABI_JSON);
    items[0].arity = items[0].arity.saturating_add(1);
    items.sort();
    assert_ne!(items, parse_golden(GOLDEN));
}

#[test]
fn comparison_is_order_independent() {
    let mut shuffled = public_entrypoints_from_abi(ABI_JSON);
    shuffled.reverse();
    shuffled.sort();
    assert_eq!(shuffled, parse_golden(GOLDEN));
}

#[test]
fn internal_and_test_only_names_are_excluded() {
    let sample = r#"{
      "functions": [
        {"name": "initialize", "signature": "initialize(admin: Address) -> Result<(), ContractError>"},
        {"name": "_internal", "signature": "_internal() -> ()"},
        {"name": "test_helper", "signature": "test_helper() -> ()"}
      ]
    }"#;
    let names: Vec<_> = public_entrypoints_from_abi(sample)
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(names, vec!["initialize".to_string()]);
}

#[test]
fn module_split_refresh_guidance_is_documented() {
    let abi_doc = include_str!("../docs/ABI.md");
    let contributing_doc = include_str!("../docs/CONTRIBUTING.md");
    let lib_src = include_str!("../src/lib.rs");
    for doc in [abi_doc, contributing_doc, lib_src] {
        assert!(
            doc.contains("--update-entrypoints-golden"),
            "golden refresh command must be documented (Issue #771)"
        );
        assert!(
            doc.contains("pub(crate)"),
            "module-internal helpers must be called out as non-ABI (Issue #771)"
        );
    }
}

#[test]
fn module_qualified_helpers_are_not_public_entrypoints() {
    let sample = r#"{
      "functions": [
        {"name": "initialize", "signature": "initialize(admin: Address) -> Result<(), ContractError>"},
        {"name": "storage::pub(crate)helper", "signature": "storage::pub(crate)helper() -> ()"},
        {"name": "audit::set_pending", "signature": "audit::set_pending() -> ()"}
      ]
    }"#;
    let names: Vec<_> = public_entrypoints_from_abi(sample)
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(names, vec!["initialize".to_string()]);
}

#[test]
fn missing_module_split_entrypoint_is_detected() {
    let mut from_golden = parse_golden(GOLDEN);
    assert!(!from_golden.is_empty(), "golden fixture must not be empty");
    from_golden.pop();
    assert_ne!(
        public_entrypoints_from_abi(ABI_JSON),
        from_golden,
        "removing an entrypoint from the golden must fail the comparison"
    );
}

#[test]
fn extra_helper_in_golden_is_detected() {
    let mut from_golden = parse_golden(GOLDEN);
    from_golden.push(Entrypoint {
        name: "pub(crate)::helper".to_string(),
        arity: 0,
    });
    from_golden.sort();
    assert_ne!(
        public_entrypoints_from_abi(ABI_JSON),
        from_golden,
        "an accidental helper export in the golden must fail the comparison"
    );
}

#[test]
fn error_codes_remain_a_separate_snapshot() {
    let error_golden = include_str!("../abi/contract_error_codes.golden");
    assert!(
        error_golden.contains("AlreadyInitialized"),
        "error-code golden must remain the source of truth for ContractError"
    );
    assert!(
        !GOLDEN.contains("AlreadyInitialized"),
        "entrypoint snapshot must not duplicate the error-enum table"
    );
}

// ── Issue #972: duplicate attestation-required getter reconciliation ─────────

#[test]
fn attestation_getter_alias_decision_is_documented_and_hidden_from_snapshot() {
    let abi_doc = include_str!("../docs/ABI.md");
    let changelog = include_str!("../CHANGELOG.md");
    let lib_src = include_str!("../src/lib.rs");

    assert!(lib_src.contains("pub fn get_attestation_required"));
    assert!(lib_src.contains("pub fn is_attestation_required"));
    assert!(
        lib_src.contains("deprecated") && lib_src.contains("get_attestation_required instead"),
        "alias must be marked deprecated in source"
    );
    assert!(
        abi_doc.contains("canonical") && abi_doc.contains("is_attestation_required()"),
        "canonical getter and deprecated alias decision must be documented in docs/ABI.md"
    );
    assert!(
        changelog.contains("get_attestation_required") && changelog.contains("is_attestation_required"),
        "getter reconciliation must be recorded in CHANGELOG.md"
    );
    assert!(
        !ABI_JSON.contains("\"name\": \"is_attestation_required\""),
        "deprecated alias must not be added to docs/abi.json"
    );
    assert!(
        !GOLDEN.contains("\"name\": \"is_attestation_required\""),
        "deprecated alias must not be added to the public-entrypoint golden"
    );
}

#[allow(deprecated)]
#[test]
fn attestation_required_alias_matches_canonical_getter() {
    use soroban_sdk::{testutils::Address as _, Address, Env};
    use trustbridge_contract::TrustBridgeContract;

    let env = Env::default();
    let admin = Address::generate(&env);
    let contract_id = env.register(TrustBridgeContract, ());
    env.as_contract(&contract_id, || {
        TrustBridgeContract::initialize(env.clone(), admin.clone()).unwrap();
        assert_eq!(
            TrustBridgeContract::is_attestation_required(env.clone()),
            TrustBridgeContract::get_attestation_required(env.clone())
        );
        assert!(!TrustBridgeContract::get_attestation_required(env.clone()));
    });

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::set_attestation_required(env.clone(), admin.clone(), true).unwrap();
        assert!(TrustBridgeContract::get_attestation_required(env.clone()));
        assert!(TrustBridgeContract::is_attestation_required(env.clone()));
    });
    env.as_contract(&contract_id, || {
        TrustBridgeContract::set_attestation_required(env.clone(), admin, false).unwrap();
        assert!(!TrustBridgeContract::get_attestation_required(env.clone()));
        assert!(!TrustBridgeContract::is_attestation_required(env.clone()));
    });
}

#[allow(deprecated)]
#[test]
fn attestation_required_alias_matches_canonical_after_failed_updates() {
    use soroban_sdk::{
        testutils::{Address as _, Ledger as _, LedgerInfo},
        Address, Env,
    };
    use trustbridge_contract::{ContractError, TrustBridgeContract};

    let env = Env::default();
    let admin = Address::generate(&env);
    let non_admin = Address::generate(&env);
    let contract_id = env.register(TrustBridgeContract, ());
    env.mock_all_auths();

    // Failure path 1: uninitialized setter fails; both getters still agree.
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::set_attestation_required(env.clone(), admin.clone(), true),
            Err(ContractError::NotInitialized)
        );
        assert_eq!(
            TrustBridgeContract::is_attestation_required(env.clone()),
            TrustBridgeContract::get_attestation_required(env.clone())
        );
        assert!(!TrustBridgeContract::get_attestation_required(env.clone()));
    });

    env.as_contract(&contract_id, || {
        TrustBridgeContract::initialize(env.clone(), admin.clone()).unwrap();
    });

    // Failure path 2: non-admin setter fails; both getters still agree.
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::set_attestation_required(env.clone(), non_admin, true),
            Err(ContractError::NotAuthorized)
        );
        assert_eq!(
            TrustBridgeContract::is_attestation_required(env.clone()),
            TrustBridgeContract::get_attestation_required(env.clone())
        );
        assert!(!TrustBridgeContract::get_attestation_required(env.clone()));
    });

    // Failure path 3: wrong network setter fails; both getters still agree.
    let info = env.ledger().get();
    let mut other_net = [0u8; 32];
    other_net[0] = 0x55;
    env.ledger().set(LedgerInfo {
        network_id: other_net,
        ..info
    });
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::set_attestation_required(env.clone(), admin, true),
            Err(ContractError::NetworkMismatch)
        );
        assert_eq!(
            TrustBridgeContract::is_attestation_required(env.clone()),
            TrustBridgeContract::get_attestation_required(env.clone())
        );
        assert!(!TrustBridgeContract::get_attestation_required(env.clone()));
    });
}
