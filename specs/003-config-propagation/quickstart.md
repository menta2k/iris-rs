# Quickstart / Validation Guide: Cluster-wide Configuration Propagation

Proves the feature end-to-end against the live 3-node `tests/e2e-cluster/` harness. These are
validation scenarios (what to run and expect), not implementation. Maps to spec Success Criteria.

## Prerequisites

- The 002 cluster harness: `tests/e2e-cluster/docker-compose.cluster.yml` (iris + kumod + Valkey per
  node; Postgres on one node; behind a load balancer), built with the `raft` feature.
- **New for 003**: a real `proxy-server` and two egress IPs owned by different nodes added to the compose
  topology, so cross-node egress can be exercised.

```bash
docker compose -f tests/e2e-cluster/docker-compose.cluster.yml up -d --build
bash tests/e2e-cluster/smoke.sh          # 002 baseline still green
bash tests/e2e-cluster/v5_config_propagation.sh   # this feature
```

## Scenario matrix (`v5_config_propagation.sh`)

| # | Checks | Spec refs |
|---|---|---|
| 1 | **Shared-intent propagation** — apply a routing/pool change on the leader; inject at each node; all three route the new way; `/cluster/status` shows every node at the new epoch. | US1, SC-001 |
| 2 | **Per-node listener correctness** — after all nodes adopt the same snapshot, each node's kumod binds its OWN address + EHLO hostname (not the leader's). | US2, FR-010/013 |
| 3 | **Cross-node egress** — with the real proxy + two IPs: a message injected on node A for an IP owned by node B egresses via node B's proxy; B binds it directly. | US2, FR-014, D7 |
| 4 | **DKIM replication** — add a signer; each node materializes the key file locally and produces a signature that verifies against the single DNS public key; grep the Raft log, Valkey, and inter-node payloads to assert the private key NEVER appears in cleartext. | US3, SC-004, FR-017–019 |
| 5 | **Rolling restart** — apply a listener change (init_checksum flips); assert nodes restart one at a time, health-checked; at no instant are all nodes down for intake. | US6, SC-006, FR-022 |
| 6 | **Rejoin convergence** — kill a node, apply a change, bring it back; it converges to the current epoch and materializes any new secrets with no manual action; status shows catch-up then in-sync. | US5, SC-005, FR-025 |
| 7 | **PG-outage refusal** — stop Postgres; attempt an apply → refused with a dependency error, NO kumod touched on any node, mail still flows; restore Postgres → the same apply succeeds and propagates. | US4, SC-003, FR-006/007/008 |

## Expected outcomes (acceptance)

- After an apply on a healthy cluster, all nodes serve the change within ~10 s (SC-001) and
  `/cluster/status` reports every node `in_sync` at the new epoch/checksum.
- Each node's effective policy differs only in node identity (listeners, direct-vs-proxy egress); the
  shared checksum is identical across nodes at the same epoch.
- DKIM signatures verify against one public key from any node; no plaintext key on any shared path.
- Config apply during a PG outage changes nothing and returns a clear dependency error; mail keeps
  flowing from on-disk policy.
- Single-node mode (clustering off) is unaffected — existing single-node suites remain green (SC-008).

## Unit / integration coverage (non-harness)

- Golden render tests: `render(snapshot, node_identity)` for two distinct node identities → correct
  per-node listeners and node-relative egress (owned → `source_address`; else → owner's
  `socks5_proxy_server`).
- Reconcile unit tests: adopt-newer-epoch, stale-epoch no-op, policy_format too-new refusal, missing-
  secret abort, lint-failure abort (contracts/node-registration.md).
- Registration unit tests: leader-only, IP-conflict rejection, intent fields ignored
  (contracts/node-registration.md).
- Apply-as-publish tests: PG-down refusal before any kumod write; single-node inline parity
  (contracts/cluster-status.md).
