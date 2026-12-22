# Security review — spec 003 cluster-wide config propagation (T050)

Scope: the propagation path added in spec 003 — apply-as-publish, the Postgres
`config_state` snapshot, the Valkey kick, the per-node reconciler, DKIM key
materialization, and the node-registration endpoint. Reviewed against Constitution
Principles V (deterministic, lint-gated rendering), VII (observability/auditability)
and VIII (security: RBAC server-side, secrets encrypted at rest, input validated at
boundaries, inter-node channel authenticated+encrypted).

## Findings — all clear

| Invariant | Evidence | Status |
|-----------|----------|--------|
| Secret material never on the wire | `ConfigSnapshot.dkim_signers` is `DkimSigner { domain, selector, key_path }` — **paths only, no key bytes** (`crates/iris-core/src/snapshot.rs:111`). The published snapshot and the epoch kick carry nothing secret. | ✅ |
| Secret material never logged | No `tracing::*` call on the reconcile/materialize path references private keys, decrypted bytes, or signing material (grep clean in `config_reconcile.rs`, `materialize.rs`). | ✅ |
| Kick payload is non-sensitive | `publish_config_kick` publishes a bare `i64` epoch on `iris.config.kick`; subscriber parses `i64` only (`crates/iris-redis/src/kick.rs`). | ✅ |
| DKIM keys encrypted at rest | Generated once centrally, AES-GCM encrypted in Postgres; each node decrypts via `Cipher` at reconcile time only. `Cipher` deliberately does not implement `Debug`. | ✅ |
| Key file materialized safely | `write_key_file` writes a sibling temp file created with mode `0600`, re-asserts `0600` via `set_permissions`, then atomically `rename`s into place — a concurrent reader never sees partial or world-readable key bytes (`crates/iris-secrets/src/materialize.rs`). | ✅ |
| Provision-before-activate | Reconcile materializes a node's key files **before** rendering/installing the policy that references the selector; materialization failure aborts the adopt (no activation of a policy whose key is absent). | ✅ |
| RBAC server-side on new endpoints | `POST /cluster/nodes/register` requires `Permission::ClusterWrite`; `/cluster/status` requires `ClusterRead` (`crates/iris-api/src/handlers/cluster.rs`). Enforced on every node. | ✅ |
| Input validated at the boundary | Registration is leader-validated (follower → 409) and egress-IP ownership is globally unique (duplicate claim → 409 conflict). Intent fields (pool/routing) are ignored, so re-registration cannot rewrite operator intent (FR-016). | ✅ |
| Apply refused without Postgres | The `config_state` write is the precondition; a Postgres outage refuses the apply with a dependency error (503) before any kumod mutation — no partial/inconsistent state. | ✅ |
| Inter-node channel | Raft RPC fronted by TLS in production; `allow_insecure` is opt-in for the trusted docker harness only (carried from spec 002, unchanged). | ✅ |

## Notes

- Plaintext DKIM key bytes exist only (a) in the leader's memory at signer creation,
  (b) AES-GCM-encrypted in Postgres, and (c) in each node's `0600` key file after it
  adopts the referencing epoch. They never enter the Raft log, Valkey, the published
  snapshot, logs, or any inter-node payload.
- The live harness check `v5_config_propagation.sh` greps node logs for
  `BEGIN … PRIVATE KEY` as a regression guard on the "never logged" invariant.

No CRITICAL/HIGH/MEDIUM issues. Cleared for merge.
