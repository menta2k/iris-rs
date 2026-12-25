# Contract: Node Identity Registration & Reconcile

Internal cluster endpoints (authenticated+encrypted inter-node channel, FR-030). Served by the leader
for registration; every node runs the reconcile client. RBAC: `cluster:write` for registration (node
service identity), `cluster:read` for status.

## POST /api/v1/cluster/nodes/register  (node → leader)

A node proposes its self-declared identity at startup and on identity change (research D5).

**Request** (JSON):
```json
{
  "node_id": "iris-2",
  "listeners": [{ "bind": "10.70.0.32", "port": 2525, "role": "mx" }],
  "hostname": "mta2.example.com",
  "spool_paths": { "data": "/var/spool/kumomta/data", "meta": "/var/spool/kumomta/meta" },
  "owned_egress_ips": ["203.0.113.6"],
  "proxy_endpoint": "10.70.0.32:5000",
  "policy_format_supported": 1
}
```

**Behaviour**:
- Only the leader accepts writes; a follower returns `409` with the leader hint (parity with config apply).
- The leader validates: well-formed binds/IPs/ports; `owned_egress_ips` not already owned by another
  `active` node. The payload MUST NOT include operator intent (pool membership, routing) — any such field
  is ignored/rejected (FR-016).
- On success: upsert the `cluster_nodes` row (facts only), `status = catching_up` (or `active` if already
  at the current epoch), return the current `config_state.epoch` + `policy_format` so the node knows what
  to converge to.
- On egress-IP conflict: do NOT persist facts; set/return `status = conflict` with the conflicting
  `node_id` and IP; surfaced in `/cluster/status` (FR-015).

**Responses**: `200` `{ "accepted": true, "target_epoch": 42, "policy_format": 1 }` ·
`409 Conflict` (not leader, or IP conflict) with a typed error · `400` (malformed) · `403` (RBAC).

**Contract tests**:
1. Valid registration on the leader → `200`, row upserted, facts match, no intent fields stored.
2. Registration on a follower → `409` + leader hint, nothing written.
3. Second node claims an IP already owned → `409` conflict, first node's ownership unchanged, conflict
   visible in status.
4. Registration carrying a `pool`/`routing` field → that field is not persisted (intent unchanged).
5. `policy_format_supported` lower than the current snapshot's `policy_format` → accepted but node is
   reported "incompatible/catching up", not `active` (D3).

## Reconcile (every node, internal loop — not a public HTTP endpoint)

Trigger: Valkey pub/sub "kick" on channel `iris.config.kick` (payload = new epoch) OR a periodic tick
(backstop, FR-004).

**Algorithm** (idempotent):
1. Read `config_state` (epoch E, checksum, snapshot, policy_format).
2. If `E <= adopted_epoch` → no-op (fencing, FR-005).
3. If `policy_format > policy_format_supported` → stay on current policy, set status "catching
   up/incompatible", do NOT render (D3).
4. Materialize required secrets locally (DKIM key files, `0600`) by decrypting from the store; if any
   fail → abort adopt, keep old policy, surface error (FR-021).
5. Load this node's identity from `cluster_nodes`; render `policy = render(snapshot, node_identity)`;
   lint-gate; if invalid → abort, keep old policy (FR-027).
6. Install: reload if `init_checksum` unchanged; else restart — subject to rollout gating (D8, below).
7. On success: set `adopted_epoch = E`, `adopted_checksum`, `status = active`.

**Contract tests**:
1. New epoch published → node adopts E, renders its own policy, status `active`, adopted_epoch == E.
2. Stale epoch (E <= adopted) → no-op, no kumod write.
3. Missing/undecryptable secret → adopt aborts, previous policy still live, error surfaced.
4. `policy_format` too new → no render, node stays on prior policy and reports incompatible.
5. Lint failure on local render → adopt aborts, previous policy still live.

## Rollout gating (restart-class changes, D8)

When step 6 requires a **restart** (init_checksum changed), nodes serialize: at most one node restarting
at a time, health-checked between; the rollout halts if a node fails to return healthy (FR-022/023).
Reload-only changes skip serialization.

**Contract tests**:
1. init_checksum-changing publish across 3 nodes → at most one restarting at any instant.
2. A node fails health post-restart → rollout halts; remaining nodes not yet restarted stay on prior
   policy; condition visible in status.
3. Reload-only publish → all nodes reload without restart serialization.
