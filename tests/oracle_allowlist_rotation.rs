//! Contract-level tests for `set_oracle_allowlist` / `get_oracle_allowlist`
//! rotation (Issue #1039).
//!
//! Exercises the allowlist through the generated contract client: unset reads,
//! admin set-and-read ordering, rotation replacing old keys, rejection of
//! proofs signed by rotated-out keys, non-admin refusal, duplicate/empty list
//! behaviour, and the `OracleAllowlistRotatedEvent` counts.

use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha256};
use soroban_sdk::{
    testutils::{Address as _, Events as _, Ledger as _, MockAuth, MockAuthInvoke},
    Address, BytesN, Env, IntoVal, String, Symbol, TryFromVal, Vec,
};
use trustbridge_contract::{
    ownership_message, ContractError, OracleProof, TrustBridgeContract, TrustBridgeContractClient,
};

const EXPIRES: u64 = 1_700_000_000;

fn oracle_key(env: &Env, seed: &[u8]) -> (BytesN<32>, SigningKey) {
    let digest = Sha256::digest(seed);
    let signing_key = SigningKey::from_bytes(&digest.into());
    let pubkey = BytesN::from_array(env, &signing_key.verifying_key().to_bytes());
    (pubkey, signing_key)
}

fn allowlist(env: &Env, keys: &[BytesN<32>]) -> Vec<BytesN<32>> {
    let mut list = Vec::new(env);
    for key in keys {
        list.push_back(key.clone());
    }
    list
}

fn proof_for(
    env: &Env,
    contract_id: &Address,
    name: &String,
    owner: &Address,
    pubkey: &BytesN<32>,
    signing_key: &SigningKey,
) -> OracleProof {
    let message = env.as_contract(contract_id, || {
        ownership_message(env, name, owner, EXPIRES)
    });
    let signature = signing_key.sign(&message.to_array());
    OracleProof {
        oracle_pubkey: pubkey.clone(),
        message,
        signature: BytesN::from_array(env, &signature.to_bytes()),
        expires_at: EXPIRES,
    }
}

/// Number of `oracle_allowlist_rotated_event` events emitted by the contract.
fn rotation_event_count(env: &Env, contract_id: &Address) -> usize {
    use soroban_sdk::xdr::{ContractEventBody, ScVal};
    let topic = ScVal::try_from_val(
        env,
        &Symbol::new(env, "oracle_allowlist_rotated_event").to_val(),
    )
    .unwrap();
    env.events()
        .all()
        .filter_by_contract(contract_id)
        .events()
        .iter()
        .filter(|e| {
            let ContractEventBody::V0(v0) = &e.body;
            v0.topics.first() == Some(&topic)
        })
        .count()
}

struct Fixture {
    env: Env,
    contract_id: Address,
    client: TrustBridgeContractClient<'static>,
    admin: Address,
    owner: Address,
    name: String,
}

fn setup() -> Fixture {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().set_timestamp(1_000);
    let contract_id = env.register(TrustBridgeContract, ());
    let client = TrustBridgeContractClient::new(&env, &contract_id);
    let admin = Address::generate(&env);
    client.initialize(&admin);
    let owner = Address::generate(&env);
    let name = String::from_str(&env, "octocat");
    client.register(&name, &owner, &Vec::new(&env));
    Fixture {
        env,
        contract_id,
        client,
        admin,
        owner,
        name,
    }
}

#[test]
fn unset_allowlist_reads_empty() {
    let f = setup();
    assert_eq!(f.client.get_oracle_allowlist().len(), 0);
    assert_eq!(rotation_event_count(&f.env, &f.contract_id), 0);
}

#[test]
fn admin_set_and_read_preserves_order() {
    let f = setup();
    let (k1, _) = oracle_key(&f.env, b"oracle-key-1");
    let (k2, _) = oracle_key(&f.env, b"oracle-key-2");
    let (k3, _) = oracle_key(&f.env, b"oracle-key-3");

    f.client
        .set_oracle_allowlist(&allowlist(&f.env, &[k1.clone(), k2.clone(), k3.clone()]));

    let read = f.client.get_oracle_allowlist();
    assert_eq!(read.len(), 3);
    assert_eq!(read.get(0).unwrap(), k1);
    assert_eq!(read.get(1).unwrap(), k2);
    assert_eq!(read.get(2).unwrap(), k3);
    assert_eq!(rotation_event_count(&f.env, &f.contract_id), 1);
}

#[test]
fn rotation_replaces_old_keys_and_rejects_rotated_out_proofs() {
    let f = setup();
    let (old_key, old_signer) = oracle_key(&f.env, b"oracle-old");
    let (new_key, new_signer) = oracle_key(&f.env, b"oracle-new");

    f.client
        .set_oracle_allowlist(&allowlist(&f.env, &[old_key.clone()]));
    assert_eq!(f.client.get_oracle_allowlist().len(), 1);

    // Rotate: the old key is gone, only the new key remains.
    f.client
        .set_oracle_allowlist(&allowlist(&f.env, &[new_key.clone()]));
    let read = f.client.get_oracle_allowlist();
    assert_eq!(read.len(), 1);
    assert_eq!(read.get(0).unwrap(), new_key);
    assert_eq!(rotation_event_count(&f.env, &f.contract_id), 2);

    // A proof signed by the rotated-out key is refused.
    let stale = proof_for(
        &f.env,
        &f.contract_id,
        &f.name,
        &f.owner,
        &old_key,
        &old_signer,
    );
    assert_eq!(
        f.client.try_verify_with_oracle_proof(&f.name, &stale),
        Err(Ok(ContractError::OracleProofNotAllowlisted))
    );
    assert!(!f.client.get_address(&f.name).unwrap().verified);

    // The new key's proof is accepted.
    let fresh = proof_for(
        &f.env,
        &f.contract_id,
        &f.name,
        &f.owner,
        &new_key,
        &new_signer,
    );
    f.client.verify_with_oracle_proof(&f.name, &fresh);
    assert!(f.client.get_address(&f.name).unwrap().verified);
}

#[test]
fn non_admin_cannot_set_allowlist() {
    let f = setup();
    let (key, _) = oracle_key(&f.env, b"oracle-key");
    let random = Address::generate(&f.env);
    let keys = allowlist(&f.env, &[key]);

    f.env.mock_auths(&[MockAuth {
        address: &random,
        invoke: &MockAuthInvoke {
            contract: &f.contract_id,
            fn_name: "set_oracle_allowlist",
            args: (keys.clone(),).into_val(&f.env),
            sub_invokes: &[],
        },
    }]);

    assert!(f.client.try_set_oracle_allowlist(&keys).is_err());
    assert_eq!(f.client.get_oracle_allowlist().len(), 0);
    assert_eq!(rotation_event_count(&f.env, &f.contract_id), 0);
}

#[test]
fn duplicate_and_empty_lists_are_stored_verbatim() {
    let f = setup();
    let (k1, _) = oracle_key(&f.env, b"oracle-key-1");
    let (k2, _) = oracle_key(&f.env, b"oracle-key-2");

    // Duplicates are not deduplicated: the list is stored as given.
    f.client
        .set_oracle_allowlist(&allowlist(&f.env, &[k1.clone(), k1.clone(), k2.clone()]));
    let read = f.client.get_oracle_allowlist();
    assert_eq!(read.len(), 3);
    assert_eq!(read.get(0).unwrap(), k1);
    assert_eq!(read.get(1).unwrap(), k1);
    assert_eq!(read.get(2).unwrap(), k2);

    // An empty list clears the allowlist and disables oracle verification.
    f.client.set_oracle_allowlist(&Vec::new(&f.env));
    assert_eq!(f.client.get_oracle_allowlist().len(), 0);
    assert_eq!(rotation_event_count(&f.env, &f.contract_id), 2);

    let (signer_key, signer) = oracle_key(&f.env, b"oracle-key-1");
    let proof = proof_for(
        &f.env,
        &f.contract_id,
        &f.name,
        &f.owner,
        &signer_key,
        &signer,
    );
    assert_eq!(
        f.client.try_verify_with_oracle_proof(&f.name, &proof),
        Err(Ok(ContractError::OracleProofNotAllowlisted))
    );
}

#[test]
fn rotation_emits_one_event_per_call_with_expected_counts() {
    let f = setup();
    let (k1, _) = oracle_key(&f.env, b"oracle-key-1");
    let (k2, _) = oracle_key(&f.env, b"oracle-key-2");

    f.client
        .set_oracle_allowlist(&allowlist(&f.env, &[k1.clone()]));
    assert_eq!(rotation_event_count(&f.env, &f.contract_id), 1);

    f.client
        .set_oracle_allowlist(&allowlist(&f.env, &[k1.clone(), k2.clone()]));
    assert_eq!(rotation_event_count(&f.env, &f.contract_id), 2);

    f.client.set_oracle_allowlist(&Vec::new(&f.env));
    assert_eq!(rotation_event_count(&f.env, &f.contract_id), 3);
}
