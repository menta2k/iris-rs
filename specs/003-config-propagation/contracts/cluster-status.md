# Contract: Config Apply (publish) & Cluster Status extensions

## PUT /api/v1/policy/apply  (changed → "apply as publish")

Existing leader-only, fenced apply, reordered per research D4. RBAC: `policy:apply`.

**Behaviour**:
1. Require quorum-backed leadership (else `409` + leader hint) — unchanged from 002.
2. Render + lint-gate the shared snapshot; invalid → `409`, nothing applied (FR-027) — unchanged.
3. Epoch CAS on `config_state.epoch` (fencing token = term) — unchanged.
4. **Write the shared snapshot + checksum + epoch + policy_format to `config_state` (Postgres).**
   - If Postgres is unreachable → **`503` dependency error, NOTHING applied, no kumod touched** on any
     node (FR-006/007). This is the bug fix: the PG write now gates any kumod mutation.
5. Publish a Valkey "kick" (`iris.config.kick` = new epoch).
6. Return `{ "epoch": E, "checksum": "…", "policy_format": N }`. The leader does **not** install to its
   own kumod inline in cluster mode — it reconciles like every node (D4). In single-node mode, the same
   call renders + records + installs locally exactly as today (FR-028).

**Contract tests**:
1. Healthy leader apply → `200`, `config_state` advanced to E+1, kick published.
2. Apply on a follower → `409` + leader hint, `config_state` unchanged.
3. Apply with Postgres down → `503`, `config_state` unchanged, NO kumod write on any node, mail still
   flows (FR-006/008).
4. Lint failure → `409`, `config_state` unchanged.
5. Single-node mode apply → `200` and local kumod updated inline (parity, FR-028).

## GET /api/v1/cluster/status  (extended)

Existing endpoint (002) gains per-node config convergence (FR-024). RBAC: `cluster:read`.

**Response** (JSON) adds, per node:
```json
{
  "leader": "iris-1",
  "quorum": true,
  "config": { "epoch": 42, "checksum": "ab12…", "policy_format": 1 },
  "nodes": [
    {
      "node_id": "iris-1", "status": "active",
      "adopted_epoch": 42, "adopted_checksum": "ab12…",
      "config_state": "in_sync",
      "owned_egress_ips": ["203.0.113.5"], "hostname": "mta1.example.com"
    },
    {
      "node_id": "iris-2", "status": "catching_up",
      "adopted_epoch": 41, "adopted_checksum": "99cd…",
      "config_state": "catching_up"
    },
    {
      "node_id": "iris-3", "status": "conflict",
      "conflict": { "reason": "egress_ip_owned_by", "ip": "203.0.113.6", "other": "iris-2" }
    }
  ],
  "rollout": { "in_progress": true, "restarting": "iris-2", "halted": false }
}
```

- `config_state` per node derived: `in_sync` when `adopted_epoch == config.epoch && adopted_checksum ==
  config.checksum`; else `catching_up`; `incompatible` when the node's `policy_format_supported <
  config.policy_format`.
- `rollout` reflects D8 orchestration: which node (if any) is restarting, and whether a rollout halted on
  an unhealthy node (FR-023).

**Contract tests**:
1. All nodes at current epoch → every node `in_sync`, no `rollout.in_progress`.
2. One node behind → that node `catching_up`, `adopted_epoch` lags, drift visible (FR-024).
3. IP conflict present → offending node `status: conflict` with the conflict detail (FR-015).
4. Restart-class rollout underway → `rollout.restarting` names exactly one node.
5. Rollout halted on unhealthy node → `rollout.halted: true` (FR-023).

## Frontend (Cluster Health page)

Extend the existing Vue Cluster Health page to show, per node: adopted config epoch + checksum,
in-sync/catching-up/incompatible/conflict badge, owned egress IPs + hostname, and the rollout banner
(which node is restarting, halted state). Read-only; `cluster:read`.
