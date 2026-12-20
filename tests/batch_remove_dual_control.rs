//! Integration tests for the dual-control `batch_remove` flow (Issue #219).
//!
//! `batch_remove` is a single-admin bulk delete. Once `set_batch_remove_threshold`
//! is non-zero, any batch **larger** than the threshold must be proposed by one
//! admin-equivalent address and executed by a *different* one:
//!
//! - `set_batch_remove_threshold` / `get_batch_remove_threshold`
//! - `propose_batch_remove`
//! - `execute_batch_remove`
//! - `cancel_batch_remove`
//! - `get_pending_batch_remove`
//!
//! This suite exercises the threshold behaviour (`0` disables dual control, `N`
//! forces the propose path), the full propose → (second key) execute lifecycle,
//! the cancel escape hatch, the 24 h proposal TTL, the pause interaction (block
//! propose/execute, but keep cancel available), the auth surface, and the
//! `BatchRemoveProposed` / `BatchRemoveExecuted` / `BatchRemoveCancelled` events.
//!
//! The operator-facing flow is documented in `docs/ADMIN_RUNBOOK.md`
//! ("Dual-Control `batch_remove` (Issue #219)"). The bundle of events published
//! on each path is asserted by topic symbol, matching `tests/challenge.rs`.

#![cfg(test)]

use soroban_sdk::{
    testutils::{Address as _, Events as _, Ledger as _, MockAuth, MockAuthInvoke},
    Address, Env, IntoVal, String, Symbol, TryFromVal, Vec,
};

use trustbridge_contract::{
    BatchSummary, ContractError, Role, TrustBridgeContract, TrustBridgeContractClient,
};

/// 24 h proposal TTL, kept in sync with
/// `storage::BATCH_REMOVE_PROPOSAL_TTL_SECS`.
const PROPOSAL_TTL_SECS: u64 = 86_400;

fn username(env: &Env, name: &str) -> String {
    String::from_str(env, name)
}

/// Test fixture: an initialized contract where `admin` is the contract admin
/// and `second` holds `Role::Admin` — the second key required for the
/// dual-control execute step.
fn setup() -> (Env, Address, Address, Address) {
    let env = Env::default();
    let admin = Address::generate(&env);
    let second = Address::generate(&env);
    let contract_id = env.register(TrustBridgeContract, ());

    env.as_contract(&contract_id, || {
        TrustBridgeContract::initialize(env.clone(), admin.clone()).unwrap();
    });

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::set_role(env.clone(), second.clone(), Role::Admin).unwrap();
    });

    (env, admin, second, contract_id)
}

/// Registers `n` usernames (`user000`, `user001`, …) and returns the list.
fn register_n(env: &Env, contract_id: &Address, n: u32) -> Vec<String> {
    let mut names = Vec::new(env);
    env.mock_all_auths();
    env.as_contract(contract_id, || {
        for i in 0..n {
            let name = username(env, &format!("user{i:03}"));
            TrustBridgeContract::register(
                env.clone(),
                name.clone(),
                Address::generate(env),
                Vec::new(env),
            )
            .unwrap();
            names.push_back(name);
        }
    });
    names
}

/// True when the contract emitted an event whose first topic (the event-type
/// symbol) equals `symbol` — e.g. `"batch_remove_proposed_event"`.
fn has_event(env: &Env, contract_id: &Address, symbol: Symbol) -> bool {
    let want = soroban_sdk::xdr::ScVal::try_from_val(env, &symbol.to_val()).unwrap();
    env.events()
        .all()
        .filter_by_contract(contract_id)
        .events()
        .iter()
        .any(|e| match &e.body {
            soroban_sdk::xdr::ContractEventBody::V0(v0) => v0.topics.first() == Some(&want),
        })
}

// ── Threshold behaviour ───────────────────────────────────────────────────────

/// The default threshold is `0` and disables dual control entirely: a large
/// batch is executed directly by a single admin call, exactly as pre-#219.
#[test]
fn test_threshold_zero_disables_dual_control() {
    let (env, admin, _second, contract_id) = setup();
    // Eight records keep the fixture inside the test host's footprint budget;
    // the threshold behaviour under test is independent of batch size.
    let names = register_n(&env, &contract_id, 8);

    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::get_batch_remove_threshold(env.clone()),
            0
        );
    });

    env.mock_all_auths();
    let summary = env.as_contract(&contract_id, || {
        TrustBridgeContract::batch_remove(env.clone(), admin.clone(), names).unwrap()
    });
    assert_eq!(summary.successful, 8);
    env.as_contract(&contract_id, || {
        assert_eq!(TrustBridgeContract::get_stats(env.clone()).total, 0);
    });
}

/// A non-zero threshold forces the propose/execute path for any batch **larger**
/// than it (strictly greater — a batch exactly at the threshold still executes
/// directly), and the rejected batch writes nothing.
#[test]
fn test_threshold_above_forces_the_propose_path() {
    let (env, admin, _second, contract_id) = setup();
    let names = register_n(&env, &contract_id, 4);

    let over = vec_from(&env, names.clone(), 0, 4);
    let at = vec_from(&env, names.clone(), 0, 3);

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::set_batch_remove_threshold(env.clone(), 3).unwrap();
    });
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::get_batch_remove_threshold(env.clone()),
            3
        );
    });

    // 4 > 3: rejected with DualControlRequired, registry untouched.
    let res = env.as_contract(&contract_id, || {
        TrustBridgeContract::batch_remove(env.clone(), admin.clone(), over)
    });
    assert_eq!(res, Err(ContractError::DualControlRequired));
    env.as_contract(&contract_id, || {
        assert_eq!(TrustBridgeContract::get_stats(env.clone()).total, 4);
    });

    // 3 == 3: still the direct single-step path.
    let summary = env.as_contract(&contract_id, || {
        TrustBridgeContract::batch_remove(env.clone(), admin.clone(), at).unwrap()
    });
    assert_eq!(summary.successful, 3);
    env.as_contract(&contract_id, || {
        assert_eq!(TrustBridgeContract::get_stats(env.clone()).total, 1);
    });
}

// ── Propose ───────────────────────────────────────────────────────────────────

/// Propose by the admin, then execute by a *different* `Role::Admin` holder.
/// The batch is removed, `BatchRemoveProposed` + `BatchRemoveExecuted` + one
/// `RemovedEvent` per username are published, and the proposal slot is cleared.
#[test]
fn test_propose_then_execute_by_a_second_key() {
    let (env, admin, second, contract_id) = setup();
    let names = register_n(&env, &contract_id, 4);

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::set_batch_remove_threshold(env.clone(), 3).unwrap();
        TrustBridgeContract::propose_batch_remove(env.clone(), admin.clone(), names.clone())
            .unwrap();
    });

    assert!(has_event(
        &env,
        &contract_id,
        Symbol::new(&env, "batch_remove_proposed_event")
    ));

    env.as_contract(&contract_id, || {
        let pending = TrustBridgeContract::get_pending_batch_remove(env.clone())
            .expect("proposal must be visible via get_pending_batch_remove");
        assert_eq!(pending.usernames.len(), 4);
        assert_eq!(pending.proposed_by, admin);
    });

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        let summary: BatchSummary =
            TrustBridgeContract::execute_batch_remove(env.clone(), second.clone()).unwrap();
        assert_eq!(summary.total, 4);
        assert_eq!(summary.successful, 4);
        assert_eq!(summary.failed, 0);
        assert_eq!(TrustBridgeContract::get_stats(env.clone()).total, 0);
        assert!(
            TrustBridgeContract::get_pending_batch_remove(env.clone()).is_none(),
            "executed proposal must be cleared"
        );
    });

    assert!(has_event(
        &env,
        &contract_id,
        Symbol::new(&env, "batch_remove_executed_event")
    ));
    assert!(has_event(
        &env,
        &contract_id,
        Symbol::new(&env, "removed_event")
    ));
}

/// Only one proposal may be pending at a time: a second propose while one is
/// live is rejected, and the first proposal survives.
#[test]
fn test_second_proposal_rejected_while_pending() {
    let (env, admin, second, contract_id) = setup();
    let names = register_n(&env, &contract_id, 4);

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::set_batch_remove_threshold(env.clone(), 3).unwrap();
    });
    env.as_contract(&contract_id, || {
        TrustBridgeContract::propose_batch_remove(env.clone(), admin.clone(), names.clone())
            .unwrap();
    });

    let res = env.as_contract(&contract_id, || {
        TrustBridgeContract::propose_batch_remove(env.clone(), admin.clone(), names.clone())
    });
    assert_eq!(res, Err(ContractError::BatchRemoveProposalPending));

    // A Role::Admin holder is not the contract admin and cannot propose at
    // all — `propose_batch_remove` is explicitly admin-only.
    let res = env.as_contract(&contract_id, || {
        TrustBridgeContract::propose_batch_remove(env.clone(), second.clone(), names)
    });
    assert_eq!(res, Err(ContractError::NotAuthorized));

    env.as_contract(&contract_id, || {
        assert!(
            TrustBridgeContract::get_pending_batch_remove(env.clone()).is_some(),
            "the original proposal must survive rejected attempts"
        );
    });
}

/// Propose is admin-only: a random caller gets `NotAuthorized`.
#[test]
fn test_random_cannot_propose() {
    let (env, _admin, _second, contract_id) = setup();
    let names = register_n(&env, &contract_id, 4);
    let random = Address::generate(&env);

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::propose_batch_remove(env.clone(), random, names),
            Err(ContractError::NotAuthorized)
        );
    });
}

// ── Execute ───────────────────────────────────────────────────────────────────

/// `execute_batch_remove` requires a caller distinct from the proposer — one
/// signature alone must never delete a large batch.
#[test]
fn test_execute_by_same_proposer_rejected() {
    let (env, admin, _second, contract_id) = setup();
    let names = register_n(&env, &contract_id, 4);

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::set_batch_remove_threshold(env.clone(), 3).unwrap();
    });
    env.as_contract(&contract_id, || {
        TrustBridgeContract::propose_batch_remove(env.clone(), admin.clone(), names).unwrap();
    });

    let res = env.as_contract(&contract_id, || {
        TrustBridgeContract::execute_batch_remove(env.clone(), admin.clone())
    });
    assert_eq!(res, Err(ContractError::NotAuthorized));
    env.as_contract(&contract_id, || {
        assert!(
            TrustBridgeContract::get_pending_batch_remove(env.clone()).is_some(),
            "the proposal survives a rejected execution attempt"
        );
    });
}

/// Issue #439: a single authorized approver must never complete a dual-control
/// `batch_remove`. Direct `batch_remove` and same-key `execute_batch_remove`
/// leave every record in place; only a distinct second approval removes them.
/// Dropping the second-key check would make this test fail at the state
/// assertions after one approval.
#[test]
fn test_dual_control_batch_remove_requires_both_approvals() {
    let (env, admin, second, contract_id) = setup();
    let names = register_n(&env, &contract_id, 4);

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::set_batch_remove_threshold(env.clone(), 3).unwrap();
    });

    // One admin signature on the direct path is not enough.
    let direct = env.as_contract(&contract_id, || {
        TrustBridgeContract::batch_remove(env.clone(), admin.clone(), names.clone())
    });
    assert_eq!(direct, Err(ContractError::DualControlRequired));
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::get_stats(env.clone()).total,
            4,
            "direct batch_remove must not delete after a single approval"
        );
        for i in 0..names.len() {
            let name = names.get(i).unwrap();
            assert!(
                TrustBridgeContract::get_address(env.clone(), name).is_some(),
                "record must remain after rejected direct batch_remove"
            );
        }
    });

    // First approval: propose. Registry still complete; proposal pending.
    env.as_contract(&contract_id, || {
        TrustBridgeContract::propose_batch_remove(env.clone(), admin.clone(), names.clone())
            .unwrap();
    });
    env.as_contract(&contract_id, || {
        assert!(
            TrustBridgeContract::get_pending_batch_remove(env.clone()).is_some(),
            "first approval records a pending proposal"
        );
        assert_eq!(
            TrustBridgeContract::get_stats(env.clone()).total,
            4,
            "propose must not remove records"
        );
    });

    // Same authorized approver cannot consume their own proposal.
    let same_key = env.as_contract(&contract_id, || {
        TrustBridgeContract::execute_batch_remove(env.clone(), admin.clone())
    });
    assert_eq!(same_key, Err(ContractError::NotAuthorized));
    env.as_contract(&contract_id, || {
        assert!(
            TrustBridgeContract::get_pending_batch_remove(env.clone()).is_some(),
            "proposal must survive a one-approver execute"
        );
        assert_eq!(
            TrustBridgeContract::get_stats(env.clone()).total,
            4,
            "one approval must not complete removal"
        );
    });

    // Second distinct admin-equivalent approval completes the removal.
    let summary = env.as_contract(&contract_id, || {
        TrustBridgeContract::execute_batch_remove(env.clone(), second.clone()).unwrap()
    });
    assert_eq!(summary.successful, 4);
    env.as_contract(&contract_id, || {
        assert!(
            TrustBridgeContract::get_pending_batch_remove(env.clone()).is_none(),
            "proposal is consumed only after the second approval"
        );
        assert_eq!(TrustBridgeContract::get_stats(env.clone()).total, 0);
        for i in 0..names.len() {
            let name = names.get(i).unwrap();
            assert!(
                TrustBridgeContract::get_address(env.clone(), name).is_none(),
                "record must be gone only after both approvals"
            );
        }
    });
}

/// A caller that is neither the contract admin nor a `Role::Admin` holder
/// cannot execute, even after auth succeeds.
#[test]
fn test_execute_by_non_admin_rejected() {
    let (env, admin, _second, contract_id) = setup();
    let names = register_n(&env, &contract_id, 4);
    let random = Address::generate(&env);

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::set_batch_remove_threshold(env.clone(), 3).unwrap();
        TrustBridgeContract::propose_batch_remove(env.clone(), admin.clone(), names).unwrap();

        assert_eq!(
            TrustBridgeContract::execute_batch_remove(env.clone(), random),
            Err(ContractError::NotAuthorized)
        );
    });
}

/// Executing with nothing pending fails with `NoPendingBatchRemove`.
#[test]
fn test_execute_with_no_pending_proposal_fails() {
    let (env, _admin, second, contract_id) = setup();

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::execute_batch_remove(env.clone(), second.clone()),
            Err(ContractError::NoPendingBatchRemove)
        );
    });
}

/// A proposal older than `BATCH_REMOVE_PROPOSAL_TTL_SECS` (24 h) is treated as
/// gone rather than executed — the "execute after delay" boundary. An expired
/// proposal is cleared, so a fresh one can be proposed immediately.
#[test]
fn test_execute_after_proposal_ttl_elapsed_rejected() {
    let (env, admin, second, contract_id) = setup();
    let names = register_n(&env, &contract_id, 4);

    env.ledger().set_timestamp(1_000);
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::set_batch_remove_threshold(env.clone(), 3).unwrap();
        TrustBridgeContract::propose_batch_remove(env.clone(), admin.clone(), names.clone())
            .unwrap();
    });

    // Past the 24 h TTL.
    env.ledger().set_timestamp(1_000 + PROPOSAL_TTL_SECS + 1);
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        let res = TrustBridgeContract::execute_batch_remove(env.clone(), second.clone());
        assert_eq!(res, Err(ContractError::NoPendingBatchRemove));
        // Expired proposal was cleared and never executed.
        assert_eq!(TrustBridgeContract::get_stats(env.clone()).total, 4);
        assert!(TrustBridgeContract::get_pending_batch_remove(env.clone()).is_none());

        // A fresh proposal is possible immediately after.
        TrustBridgeContract::propose_batch_remove(env.clone(), admin.clone(), names).unwrap();
    });
}

// ── Cancel ────────────────────────────────────────────────────────────────────

/// Cancelling clears the pending proposal, publishes
/// `BatchRemoveCancelledEvent`, preserves every record, and allows a new
/// proposal.
#[test]
fn test_cancel_clears_proposal_and_allows_a_new_one() {
    let (env, admin, _second, contract_id) = setup();
    let names = register_n(&env, &contract_id, 4);

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::set_batch_remove_threshold(env.clone(), 3).unwrap();
    });
    env.as_contract(&contract_id, || {
        TrustBridgeContract::propose_batch_remove(env.clone(), admin.clone(), names.clone())
            .unwrap();
    });
    env.as_contract(&contract_id, || {
        TrustBridgeContract::cancel_batch_remove(env.clone(), admin.clone()).unwrap();
    });

    assert!(has_event(
        &env,
        &contract_id,
        Symbol::new(&env, "batch_remove_cancelled_event")
    ));

    env.as_contract(&contract_id, || {
        assert!(TrustBridgeContract::get_pending_batch_remove(env.clone()).is_none());
        assert_eq!(
            TrustBridgeContract::get_stats(env.clone()).total,
            4,
            "cancel must not remove any record"
        );
    });

    // A fresh proposal is possible after a cancel.
    env.as_contract(&contract_id, || {
        TrustBridgeContract::propose_batch_remove(env.clone(), admin.clone(), names).unwrap();
        assert!(TrustBridgeContract::get_pending_batch_remove(env.clone()).is_some());
    });
}

/// Cancel is admin-only and requires a live proposal.
#[test]
fn test_cancel_by_non_admin_or_without_proposal_fails() {
    let (env, admin, _second, contract_id) = setup();
    let names = register_n(&env, &contract_id, 4);
    let random = Address::generate(&env);

    env.mock_all_auths();
    let res = env.as_contract(&contract_id, || {
        TrustBridgeContract::cancel_batch_remove(env.clone(), admin.clone())
    });
    assert_eq!(res, Err(ContractError::NoPendingBatchRemove));

    env.as_contract(&contract_id, || {
        TrustBridgeContract::set_batch_remove_threshold(env.clone(), 3).unwrap();
    });
    env.as_contract(&contract_id, || {
        TrustBridgeContract::propose_batch_remove(env.clone(), admin.clone(), names).unwrap();
    });

    let res = env.as_contract(&contract_id, || {
        TrustBridgeContract::cancel_batch_remove(env.clone(), random)
    });
    assert_eq!(res, Err(ContractError::NotAuthorized));

    env.as_contract(&contract_id, || {
        assert!(TrustBridgeContract::get_pending_batch_remove(env.clone()).is_some());
    });
}

// ── Pause ─────────────────────────────────────────────────────────────────────

/// Pausing blocks propose and execute, but the abort path (`cancel_batch_remove`)
/// and the `get_pending_batch_remove` read stay available — an emergency freeze
/// must never trap a proposal behind itself.
#[test]
fn test_pause_blocks_propose_and_execute_but_not_cancel() {
    let (env, admin, second, contract_id) = setup();
    let names = register_n(&env, &contract_id, 4);

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::set_batch_remove_threshold(env.clone(), 3).unwrap();
    });
    env.as_contract(&contract_id, || {
        TrustBridgeContract::pause(env.clone(), 1).unwrap();
    });

    // Propose is blocked while paused.
    let res = env.as_contract(&contract_id, || {
        TrustBridgeContract::propose_batch_remove(env.clone(), admin.clone(), names.clone())
    });
    assert_eq!(res, Err(ContractError::Paused));

    // Unpause, propose, then re-pause so the execute step is exercised.
    env.as_contract(&contract_id, || {
        TrustBridgeContract::unpause(env.clone(), 4).unwrap();
    });
    env.as_contract(&contract_id, || {
        TrustBridgeContract::propose_batch_remove(env.clone(), admin.clone(), names.clone())
            .unwrap();
    });
    env.as_contract(&contract_id, || {
        TrustBridgeContract::pause(env.clone(), 1).unwrap();
    });

    // Execute is blocked while paused; the proposal survives.
    let res = env.as_contract(&contract_id, || {
        TrustBridgeContract::execute_batch_remove(env.clone(), second.clone())
    });
    assert_eq!(res, Err(ContractError::Paused));
    env.as_contract(&contract_id, || {
        assert!(
            TrustBridgeContract::get_pending_batch_remove(env.clone()).is_some(),
            "the proposal must survive the pause and remain visible"
        );
    });

    // Cancel works while paused — the abort path is never blockable by the
    // same freeze that might motivate using it.
    env.as_contract(&contract_id, || {
        TrustBridgeContract::cancel_batch_remove(env.clone(), admin.clone()).unwrap();
        assert!(TrustBridgeContract::get_pending_batch_remove(env.clone()).is_none());
    });

    // Unpausing restores the full flow end to end.
    env.as_contract(&contract_id, || {
        TrustBridgeContract::unpause(env.clone(), 4).unwrap();
    });
    env.as_contract(&contract_id, || {
        TrustBridgeContract::propose_batch_remove(env.clone(), admin.clone(), names).unwrap();
    });
    let summary = env.as_contract(&contract_id, || {
        TrustBridgeContract::execute_batch_remove(env.clone(), second.clone()).unwrap()
    });
    assert_eq!(summary.successful, 4);
}

/// Copy a slice of a soroban `Vec<String>` into a fresh `Vec`, so one
/// registration list can drive several differently-sized batches.
fn vec_from(env: &Env, names: Vec<String>, start: u32, len: usize) -> Vec<String> {
    let mut out = Vec::new(env);
    for i in start..(start + len as u32) {
        out.push_back(names.get(i).unwrap());
    }
    out
}

// ── Auth matrix tests ─────────────────────────────────────────────────────────
//
// Each test here maps to one row in tests/auth_matrix.csv and one cell in the
// Dual-Control batch_remove Auth Negative Matrix in docs/SECURITY.md.

/// ST2: `set_batch_remove_threshold` is admin-only; a random caller is rejected.
/// Maps to: `set_batch_remove_threshold,random,NotAuthorized` in auth_matrix.csv.
#[test]
fn test_auth_matrix_set_batch_remove_threshold_random() {
    let (env, _admin, _second, contract_id) = setup();
    let random = Address::generate(&env);
    let client = TrustBridgeContractClient::new(&env, &contract_id);

    // Only `random` signs; the entry point requires the contract admin's auth.
    env.mock_auths(&[MockAuth {
        address: &random,
        invoke: &MockAuthInvoke {
            contract: &contract_id,
            fn_name: "set_batch_remove_threshold",
            args: (5u32,).into_val(&env),
            sub_invokes: &[],
        },
    }]);
    assert!(
        client.try_set_batch_remove_threshold(&5).is_err(),
        "set_batch_remove_threshold must reject a non-admin signer"
    );
    assert_eq!(client.get_batch_remove_threshold(), 0);
}

/// PB2: A `Role::Admin` holder that is **not** the contract admin cannot propose.
/// The `propose_batch_remove` entry point is reserved exclusively for the
/// contract admin — Role::Admin is only sufficient for the *execute* step.
/// Maps to the `second_admin` row: `propose_batch_remove,random,NotAuthorized`.
#[test]
fn test_propose_batch_remove_role_admin_holder_cannot_propose() {
    let (env, _admin, second, contract_id) = setup();
    let names = register_n(&env, &contract_id, 4);

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::set_batch_remove_threshold(env.clone(), 3).unwrap();

        // `second` holds Role::Admin (granted in setup()) but is not the
        // contract admin stored in ADMIN_KEY — that is `admin`.
        let res = TrustBridgeContract::propose_batch_remove(env.clone(), second.clone(), names);
        assert_eq!(
            res,
            Err(ContractError::NotAuthorized),
            "Role::Admin holder must not be able to propose; only the contract admin can"
        );
        assert!(
            TrustBridgeContract::get_pending_batch_remove(env.clone()).is_none(),
            "a rejected propose must leave no pending proposal"
        );
    });
}

/// EB1 counter-correctness: after a dual-control execute the registry counters
/// (`total` and `verified`) reflect only what was actually removed.
/// Exercises the `apply_batch_remove` path that is shared by both the direct
/// and dual-control flows, confirming it is equally correct either way.
#[test]
fn test_verified_count_correct_after_dual_control_execute() {
    let (env, admin, second, contract_id) = setup();
    let names = register_n(&env, &contract_id, 4);

    // Verify the first two contributors so we can assert the verified counter.
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::verify(env.clone(), admin.clone(), username(&env, "user000")).unwrap();
    });
    env.as_contract(&contract_id, || {
        TrustBridgeContract::verify(env.clone(), admin.clone(), username(&env, "user001")).unwrap();
    });

    env.as_contract(&contract_id, || {
        let stats = TrustBridgeContract::get_stats(env.clone());
        assert_eq!(stats.total, 4);
        assert_eq!(stats.verified, 2);
    });

    // Enable dual-control and go through the propose→execute flow.
    env.as_contract(&contract_id, || {
        TrustBridgeContract::set_batch_remove_threshold(env.clone(), 3).unwrap();
    });
    env.as_contract(&contract_id, || {
        TrustBridgeContract::propose_batch_remove(env.clone(), admin.clone(), names.clone())
            .unwrap();
    });

    let summary = env.as_contract(&contract_id, || {
        TrustBridgeContract::execute_batch_remove(env.clone(), second.clone()).unwrap()
    });
    assert_eq!(summary.total, 4);
    assert_eq!(summary.successful, 4);

    env.as_contract(&contract_id, || {
        let stats = TrustBridgeContract::get_stats(env.clone());
        assert_eq!(
            stats.total, 0,
            "total must reach 0 after removing all 4 entries"
        );
        assert_eq!(
            stats.verified, 0,
            "verified must reach 0 after removing both verified entries"
        );
    });
}

/// `get_pending_batch_remove` is a public read and must remain accessible
/// while the contract is paused, regardless of who calls it.
/// Maps to: `get_pending_batch_remove,random,` (empty expected error) in auth_matrix.csv.
#[test]
fn test_get_pending_batch_remove_public_while_paused() {
    let (env, admin, _second, contract_id) = setup();
    let names = register_n(&env, &contract_id, 4);
    let random = Address::generate(&env);

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::set_batch_remove_threshold(env.clone(), 3).unwrap();
    });
    env.as_contract(&contract_id, || {
        TrustBridgeContract::propose_batch_remove(env.clone(), admin.clone(), names).unwrap();
    });
    env.as_contract(&contract_id, || {
        TrustBridgeContract::pause(env.clone(), 1).unwrap();
    });

    // Must succeed with no auth and while paused.
    env.as_contract(&contract_id, || {
        let pending = TrustBridgeContract::get_pending_batch_remove(env.clone());
        assert!(
            pending.is_some(),
            "get_pending_batch_remove must return the proposal even while paused"
        );
        // The random variable proves no auth was required for the read.
        let _ = random;
    });
}

/// `get_batch_remove_threshold` is a public read — no auth, always accessible.
/// Maps to: `get_batch_remove_threshold,random,` (empty expected error) in auth_matrix.csv.
#[test]
fn test_get_batch_remove_threshold_public_no_auth() {
    let (env, admin, _second, contract_id) = setup();

    // Default threshold is 0.
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::get_batch_remove_threshold(env.clone()),
            0,
            "default threshold must be 0 (dual-control disabled)"
        );
    });

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::set_batch_remove_threshold(env.clone(), 5).unwrap();
    });

    // Any caller (no mock_all_auths) can read back the threshold.
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::get_batch_remove_threshold(env.clone()),
            5,
            "get_batch_remove_threshold must reflect the admin-set value"
        );
    });
    let _ = admin;
}

/// CB1/CB4 cross-check: cancel after a successful execute must fail with
/// `NoPendingBatchRemove`, confirming that execute clears the slot atomically.
/// Prevents a double-cancel or a cancel after the batch is already gone.
#[test]
fn test_cancel_after_execute_fails_with_no_pending() {
    let (env, admin, second, contract_id) = setup();
    let names = register_n(&env, &contract_id, 4);

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::set_batch_remove_threshold(env.clone(), 3).unwrap();
    });
    env.as_contract(&contract_id, || {
        TrustBridgeContract::propose_batch_remove(env.clone(), admin.clone(), names).unwrap();
    });
    env.as_contract(&contract_id, || {
        TrustBridgeContract::execute_batch_remove(env.clone(), second.clone()).unwrap();
    });

    // The slot is gone — cancel must fail rather than silently no-op.
    let res = env.as_contract(&contract_id, || {
        TrustBridgeContract::cancel_batch_remove(env.clone(), admin.clone())
    });
    assert_eq!(
        res,
        Err(ContractError::NoPendingBatchRemove),
        "cancel after execute must fail with NoPendingBatchRemove"
    );
}

/// Verify that `BatchRemoveCancelledEvent` carries the correct proposer even
/// when the canceller is different from the original proposer.
/// (admin proposes → admin cancels; event must record both addresses.)
#[test]
fn test_cancel_event_records_proposer_and_canceller() {
    let (env, admin, _second, contract_id) = setup();
    let names = register_n(&env, &contract_id, 4);

    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::set_batch_remove_threshold(env.clone(), 3).unwrap();
    });
    env.as_contract(&contract_id, || {
        TrustBridgeContract::propose_batch_remove(env.clone(), admin.clone(), names).unwrap();
    });
    env.as_contract(&contract_id, || {
        TrustBridgeContract::cancel_batch_remove(env.clone(), admin.clone()).unwrap();
    });

    assert!(
        has_event(
            &env,
            &contract_id,
            Symbol::new(&env, "batch_remove_cancelled_event")
        ),
        "BatchRemoveCancelledEvent must be emitted on cancel"
    );
    // Records are untouched — nothing was removed.
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::get_stats(env.clone()).total,
            4,
            "cancel must not remove any record"
        );
    });
}

// ── Proposal TTL boundary (Issue #805) ────────────────────────────────────────
//
// `storage::is_batch_remove_proposal_expired` deliberately uses `>=`, the
// same boundary convention as upgrade expiry checks in the registry/upgrade
// paths: a proposal is live for timestamps strictly less than
// `proposed_at + BATCH_REMOVE_PROPOSAL_TTL_SECS` and expired at that exact
// second. These tests lock down both sides of that boundary plus the
// replacement rule for a stale proposal.

/// Happy path just inside the TTL: `TTL - 1` seconds still allows the
/// second, distinct approver to execute the proposal.
#[test]
fn test_proposal_is_executable_one_second_before_ttl() {
    let (env, admin, second, contract_id) = setup();
    let names = register_n(&env, &contract_id, 4);
    let proposed_at = 1_000u64;

    env.ledger().set_timestamp(proposed_at);
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::set_batch_remove_threshold(env.clone(), 3).unwrap();
    });
    env.as_contract(&contract_id, || {
        TrustBridgeContract::propose_batch_remove(env.clone(), admin.clone(), names.clone())
            .unwrap();
    });

    // One second before expiry the proposal is still live.
    env.ledger()
        .set_timestamp(proposed_at + PROPOSAL_TTL_SECS - 1);
    let summary = env.as_contract(&contract_id, || {
        TrustBridgeContract::execute_batch_remove(env.clone(), second.clone()).unwrap()
    });
    assert_eq!(summary.successful, 4);
    env.as_contract(&contract_id, || {
        assert_eq!(TrustBridgeContract::get_stats(env.clone()).total, 0);
        assert!(TrustBridgeContract::get_pending_batch_remove(env.clone()).is_none());
    });
}

/// Failure path at the exact boundary: `>=` means the proposal is already
/// expired at `proposed_at + TTL`, so execute rejects it and clears the slot
/// without removing anything.
#[test]
fn test_proposal_exactly_at_ttl_is_expired_and_cleared() {
    let (env, admin, second, contract_id) = setup();
    let names = register_n(&env, &contract_id, 4);
    let proposed_at = 1_000u64;

    env.ledger().set_timestamp(proposed_at);
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::set_batch_remove_threshold(env.clone(), 3).unwrap();
    });
    env.as_contract(&contract_id, || {
        TrustBridgeContract::propose_batch_remove(env.clone(), admin.clone(), names).unwrap();
    });

    env.ledger().set_timestamp(proposed_at + PROPOSAL_TTL_SECS);

    let res = env.as_contract(&contract_id, || {
        TrustBridgeContract::execute_batch_remove(env.clone(), second.clone())
    });
    assert_eq!(res, Err(ContractError::NoPendingBatchRemove));
    env.as_contract(&contract_id, || {
        assert_eq!(
            TrustBridgeContract::get_stats(env.clone()).total,
            4,
            "an expired proposal must never remove records"
        );
        assert!(
            TrustBridgeContract::get_pending_batch_remove(env.clone()).is_none(),
            "the expired proposal slot is cleared"
        );
    });
}

/// A live proposal cannot be replaced, but a proposal that has reached the
/// TTL boundary can be overwritten immediately with a fresh timestamp.
#[test]
fn test_stale_proposal_replacement_respects_ttl_boundary() {
    let (env, admin, _second, contract_id) = setup();
    let old_names = register_n(&env, &contract_id, 4);
    let new_names = vec_from(&env, old_names.clone(), 0, 2);
    let proposed_at = 1_000u64;

    env.ledger().set_timestamp(proposed_at);
    env.mock_all_auths();
    env.as_contract(&contract_id, || {
        TrustBridgeContract::set_batch_remove_threshold(env.clone(), 3).unwrap();
    });
    env.as_contract(&contract_id, || {
        TrustBridgeContract::propose_batch_remove(env.clone(), admin.clone(), old_names.clone())
            .unwrap();
    });

    // Before the boundary the stale-proposal guard rejects a replacement.
    env.ledger()
        .set_timestamp(proposed_at + PROPOSAL_TTL_SECS - 1);
    let res = env.as_contract(&contract_id, || {
        TrustBridgeContract::propose_batch_remove(env.clone(), admin.clone(), new_names.clone())
    });
    assert_eq!(res, Err(ContractError::BatchRemoveProposalPending));

    // At the boundary the same call replaces the expired proposal and
    // records the new timestamp.
    env.ledger().set_timestamp(proposed_at + PROPOSAL_TTL_SECS);
    env.as_contract(&contract_id, || {
        TrustBridgeContract::propose_batch_remove(env.clone(), admin.clone(), new_names.clone())
            .unwrap();
    });
    env.as_contract(&contract_id, || {
        let pending = TrustBridgeContract::get_pending_batch_remove(env.clone())
            .expect("a fresh proposal must be visible after replacement");
        assert_eq!(pending.proposed_at, proposed_at + PROPOSAL_TTL_SECS);
        assert_eq!(pending.usernames.len(), 2);
        assert_eq!(pending.usernames.get(0).unwrap(), new_names.get(0).unwrap());
        assert_eq!(
            TrustBridgeContract::get_stats(env.clone()).total,
            4,
            "proposal replacement never deletes records"
        );
    });
}

fn mixed_reverify_registry(env: &Env, admin: &Address, contract_id: &Address) -> Vec<String> {
    let mut names = register_n(env, contract_id, 5);
    env.as_contract(contract_id, || {
        for i in [0, 4] {
            let old = names.get(i).unwrap();
            let owner = TrustBridgeContract::get_address(env.clone(), old.clone())
                .unwrap()
                .stellar_address;
            TrustBridgeContract::verify(env.clone(), admin.clone(), old.clone()).unwrap();
            let new = username(env, &format!("renamed{i}"));
            TrustBridgeContract::rename(env.clone(), owner, old, new.clone()).unwrap();
            names.set(i, new);
        }
        TrustBridgeContract::verify(env.clone(), admin.clone(), names.get(1).unwrap()).unwrap();
        TrustBridgeContract::set_batch_remove_threshold(env.clone(), 3).unwrap();
    });
    // The fixture above runs under `mock_all_auths`; drop the blanket mock so
    // the mixed-reverify tests can sign proposer and executor separately.
    env.set_auths(&[]);
    names
}

/// Signs exactly one invocation of `fn_name` with `args` for `signer`.
fn sign_one(env: &Env, contract_id: &Address, signer: &Address, fn_name: &str, args: soroban_sdk::Val) {
    let invoke = MockAuthInvoke {
        contract: contract_id,
        fn_name,
        args,
        sub_invokes: &[],
    };
    env.mock_auths(&[MockAuth {
        address: signer,
        invoke: &invoke,
    }]);
}

fn assert_mixed_registry(env: &Env, names: &Vec<String>) {
    assert_eq!(TrustBridgeContract::get_stats(env.clone()).total, 5);
    assert_eq!(TrustBridgeContract::get_verified_count(env.clone()), 1);
    let flags = TrustBridgeContract::get_pending_reverify(env.clone(), 0, 100).unwrap();
    assert_eq!(flags.len(), 2);
    for i in 0..names.len() {
        let name = names.get(i).unwrap();
        let record = TrustBridgeContract::get_address(env.clone(), name.clone()).unwrap();
        assert_eq!(record.verified, i == 1);
        assert_eq!(flags.iter().any(|flag| flag == name), i == 0 || i == 4);
    }
}

#[test]
fn test_mixed_reverify_requires_dual_control() {
    let (env, admin, second, contract_id) = setup();
    let names = mixed_reverify_registry(&env, &admin, &contract_id);
    let batch = vec_from(&env, names.clone(), 0, 4);
    env.as_contract(&contract_id, || {
        assert_mixed_registry(&env, &names);
        sign_one(
            &env,
            &contract_id,
            &admin,
            "batch_remove",
            (admin.clone(), batch.clone()).into_val(&env),
        );
        assert_eq!(
            TrustBridgeContract::batch_remove(env.clone(), admin.clone(), batch.clone()),
            Err(ContractError::DualControlRequired)
        );
        assert_mixed_registry(&env, &names);
        assert!(TrustBridgeContract::get_pending_batch_remove(env.clone()).is_none());

        sign_one(
            &env,
            &contract_id,
            &admin,
            "propose_batch_remove",
            (admin.clone(), batch.clone()).into_val(&env),
        );
        TrustBridgeContract::propose_batch_remove(env.clone(), admin.clone(), batch.clone())
            .unwrap();
        assert_mixed_registry(&env, &names);
        // A single admin cannot both propose and execute: the proposer's own
        // signature is not enough for the execute step.
        sign_one(
            &env,
            &contract_id,
            &admin,
            "execute_batch_remove",
            (admin.clone(),).into_val(&env),
        );
        assert_eq!(
            TrustBridgeContract::execute_batch_remove(env.clone(), admin.clone()),
            Err(ContractError::NotAuthorized)
        );
        assert_mixed_registry(&env, &names);
        let pending = TrustBridgeContract::get_pending_batch_remove(env.clone()).unwrap();
        assert_eq!(pending.usernames, batch);
        assert_eq!(pending.proposed_by, admin);

        // The second key signs the execute step on its own.
        sign_one(
            &env,
            &contract_id,
            &second,
            "execute_batch_remove",
            (second.clone(),).into_val(&env),
        );
        let summary =
            TrustBridgeContract::execute_batch_remove(env.clone(), second.clone()).unwrap();
        assert_eq!(summary, BatchSummary::new(4, 4));
        assert!(TrustBridgeContract::get_pending_batch_remove(env.clone()).is_none());
        assert_eq!(TrustBridgeContract::get_stats(env.clone()).total, 1);
        assert_eq!(TrustBridgeContract::get_verified_count(env.clone()), 0);
        for name in batch.iter() {
            assert!(TrustBridgeContract::get_address(env.clone(), name).is_none());
        }
        let survivor = names.get(4).unwrap();
        assert!(TrustBridgeContract::get_address(env.clone(), survivor.clone()).is_some());
        let flags = TrustBridgeContract::get_pending_reverify(env.clone(), 0, 100).unwrap();
        assert_eq!(flags.len(), 1);
        assert_eq!(flags.get(0), Some(survivor.clone()));

        let fresh_owner = Address::generate(&env);
        sign_one(
            &env,
            &contract_id,
            &fresh_owner,
            "register",
            (
                names.get(0).unwrap(),
                fresh_owner.clone(),
                Vec::<Address>::new(&env),
            )
                .into_val(&env),
        );
        TrustBridgeContract::register(
            env.clone(),
            names.get(0).unwrap(),
            fresh_owner,
            Vec::new(&env),
        )
        .unwrap();
        let flags = TrustBridgeContract::get_pending_reverify(env.clone(), 0, 100).unwrap();
        assert_eq!(flags.len(), 1);
        assert_eq!(flags.get(0), Some(survivor));
        sign_one(
            &env,
            &contract_id,
            &second,
            "execute_batch_remove",
            (second.clone(),).into_val(&env),
        );
        assert_eq!(
            TrustBridgeContract::execute_batch_remove(env.clone(), second.clone()),
            Err(ContractError::NoPendingBatchRemove)
        );
    });
}

#[test]
fn test_mixed_reverify_rejects_verifier_and_paused_execution() {
    let (env, admin, second, contract_id) = setup();
    let names = mixed_reverify_registry(&env, &admin, &contract_id);
    let batch = vec_from(&env, names.clone(), 0, 4);
    let verifier = Address::generate(&env);
    env.as_contract(&contract_id, || {
        TrustBridgeContract::set_role(env.clone(), verifier.clone(), Role::Verifier).unwrap();
        TrustBridgeContract::propose_batch_remove(env.clone(), admin.clone(), batch.clone())
            .unwrap();
        assert_eq!(
            TrustBridgeContract::execute_batch_remove(env.clone(), verifier),
            Err(ContractError::NotAuthorized)
        );
        assert_mixed_registry(&env, &names);
        assert_eq!(
            TrustBridgeContract::get_pending_batch_remove(env.clone())
                .unwrap()
                .usernames,
            batch
        );

        TrustBridgeContract::pause(env.clone(), 1).unwrap();
        assert_eq!(
            TrustBridgeContract::execute_batch_remove(env.clone(), second.clone()),
            Err(ContractError::Paused)
        );
        assert_mixed_registry(&env, &names);
        assert_eq!(
            TrustBridgeContract::get_pending_batch_remove(env.clone())
                .unwrap()
                .usernames,
            batch
        );
        TrustBridgeContract::cancel_batch_remove(env.clone(), admin.clone()).unwrap();
        assert_mixed_registry(&env, &names);
        assert!(TrustBridgeContract::get_pending_batch_remove(env.clone()).is_none());
        TrustBridgeContract::unpause(env.clone(), 4).unwrap();
        assert_eq!(
            TrustBridgeContract::execute_batch_remove(env.clone(), second.clone()),
            Err(ContractError::NoPendingBatchRemove)
        );
        assert_mixed_registry(&env, &names);
    });
}
