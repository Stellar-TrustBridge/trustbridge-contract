# TrustBridge Contract Docs

| Doc | Description |
|-----|-------------|
| [ARCHITECTURE.md](./ARCHITECTURE.md) | Storage layout, auth, events, data flow |
| [ABI.md](./ABI.md) | Functions, events, types, and errors |
| [DEPLOYMENT.md](./DEPLOYMENT.md) | Testnet / mainnet deploy guide |
| [EVENT_INDEXING.md](./EVENT_INDEXING.md) | Event consumption, idempotency, lag detection |
| [DASHBOARD_SYNC.md](./DASHBOARD_SYNC.md) | Dashboard sync notes & pagination |
| [STORAGE_KEYS.md](./STORAGE_KEYS.md) | On-chain storage key inventory |
| [STORAGE_RENT.md](./STORAGE_RENT.md) | TTL and rent operations |
| [STORAGE_RENT_ESTIMATOR.md](./STORAGE_RENT_ESTIMATOR.md) | Rent estimator usage & schema |
| [STORAGE_FOOTPRINT.md](./STORAGE_FOOTPRINT.md) | Storage footprint estimates |
| [CONTRACT_HEALTH.md](./CONTRACT_HEALTH.md) | Health snapshot specification |
| [BENCHMARK_BUDGETS.md](./BENCHMARK_BUDGETS.md) | CPU/memory budget baselines |
| [REGISTRY_INVARIANTS.md](./REGISTRY_INVARIANTS.md) | Registry invariants & fuzzing |
| [SECURITY.md](./SECURITY.md) | Threat model & security considerations |
| [SECURITY_POLINRIDER.md](./SECURITY_POLINRIDER.md) | PolinRider malware scanner: what it flags, CI check, local runs, false positives |
| [ADMIN_RUNBOOK.md](./ADMIN_RUNBOOK.md) | Operator runbook & emergency procedures |
| [CONTRIBUTING.md](./CONTRIBUTING.md) | Development workflow & PR standards |
| [FUTURENET_ONBOARDING.md](./FUTURENET_ONBOARDING.md) | Futurenet setup |
| [TESTNET_CHECKLIST.md](./TESTNET_CHECKLIST.md) | Testnet checklist |
| [subgraph/README.md](./subgraph/README.md) | Subgraph indexing guide & GraphQL schema |
| [../scripts/README.md](../scripts/README.md) | Operator script inventory: purpose, `make` target, tools, network, writes |

Every `docs/*.md` file must have a row in this index. Check locally with
`make docs-index-check` (fails and names any unlisted file; no network).
