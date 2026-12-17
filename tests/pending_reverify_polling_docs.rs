const SUBGRAPH: &str = include_str!("../docs/subgraph/README.md");
const ABI: &str = include_str!("../docs/ABI.md");
const DASHBOARD: &str = include_str!("../docs/DASHBOARD_SYNC.md");
const EVENT_INDEXING: &str = include_str!("../docs/EVENT_INDEXING.md");

fn check_polling_docs(
    subgraph: &str,
    abi: &str,
    dashboard: &str,
    event_indexing: &str,
) -> Result<(), &'static str> {
    if !subgraph.contains("every 5 minutes")
        || !subgraph.contains("get_pending_reverify(offset, 100)")
        || !subgraph.contains("including after an empty page")
        || !subgraph.contains("restart the sweep at offset zero")
        || !subgraph.contains("[\"alice\", \"octocat\"]")
    {
        return Err("subgraph polling example is incomplete");
    }

    for docs in [abi, dashboard, event_indexing] {
        if !docs.contains("get_pending_reverify")
            || !docs.contains("index_gen")
            || !docs.contains("NotInitialized")
            || !docs.contains("InvalidBatchSize")
            || !docs.contains("NetworkMismatch")
        {
            return Err("polling contract or error handling is inconsistent");
        }
    }
    Ok(())
}

#[test]
fn polling_docs_cover_successful_sparse_sweep() {
    assert_eq!(
        check_polling_docs(SUBGRAPH, ABI, DASHBOARD, EVENT_INDEXING),
        Ok(())
    );
}

#[test]
fn polling_docs_reject_missing_limit_failure_handling() {
    let abi_without_limit_error = ABI.replace("InvalidBatchSize", "InvalidLimit");
    assert_eq!(
        check_polling_docs(SUBGRAPH, &abi_without_limit_error, DASHBOARD, EVENT_INDEXING),
        Err("polling contract or error handling is inconsistent")
    );
}

#[test]
fn polling_docs_reject_missing_network_failure_handling() {
    let dashboard_without_network_error = DASHBOARD.replace("NetworkMismatch", "NetworkError");
    assert_eq!(
        check_polling_docs(SUBGRAPH, ABI, &dashboard_without_network_error, EVENT_INDEXING),
        Err("polling contract or error handling is inconsistent")
    );
}
