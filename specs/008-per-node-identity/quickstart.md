# Quickstart / Validation: per-node cluster identity

Validates the spec's user stories end to end. Prereqs: a multi-node cluster (e.g. the
`tests/e2e-cluster` harness or the Proxmox 3-node cluster), an operator session with
`cluster:write`, and requests directed at the leader (the admin balancer already routes
there via `/api/v1/cluster/leader-health`).

References: [contracts/cluster-node-identity.md](./contracts/cluster-node-identity.md),
[data-model.md](./data-model.md).

## Scenario A — US1: add a per-node submission listener, no restart

1. `GET /api/v1/cluster/nodes/iris-1` → note current listeners.
2. `PUT /api/v1/cluster/nodes/iris-1/listeners` with a `submission` listener bound to
   `10.1.111.81:587`.
3. Within one reconcile interval (~5s), confirm on `iris-1` that its generated policy
   now includes that listener (e.g. inspect the rendered config / preview), **without**
   restarting `iris-1`.
4. Confirm `iris-2`/`iris-3` rendered output is unchanged.

Expected: steps 2–4 succeed; the new listener appears only on `iris-1`.

## Scenario B — US1 negative: validation + authz

1. `PUT …/iris-1/listeners` with `bind = "not-an-ip"` → **400**, nothing changes.
2. Same with `port = 70000` → **400**; with `kind = "relay"` → **400**.
3. Two listeners on `iris-1` sharing `0.0.0.0:25` → **400** (duplicate bind).
4. As a user without `cluster:write` → **403**; `GET` still works with `cluster:read`.
5. Send the `PUT` to a follower node directly → **409** with the leader hint.

## Scenario C — US2: egress identity + conflict

1. `PUT /api/v1/cluster/nodes/iris-2/egress` with
   `owned_egress_ips = ["185.117.188.127"]`, `proxy_endpoint = "10.1.111.82:5000"`.
2. Confirm after reconcile that `iris-2` binds that IP directly and `iris-1`/`iris-3`
   are configured to reach it via `10.1.111.82:5000` (SOCKS5 proxy source-address).
3. Attempt `PUT …/iris-3/egress` claiming the same `185.117.188.127` → **409 conflict**
   naming `iris-2`; `iris-3` unchanged.
4. Malformed IP or `proxy_endpoint` → **400**.

## Scenario D — US3: seed-once + registry wins + determinism

1. Bring up a fresh node whose config declares listeners → confirm its `cluster_nodes`
   row is seeded from config on first registration.
2. Edit that node's listeners via the API (Scenario A), then restart the node →
   confirm the **registry** value is retained (the restart does not revert to the
   config file).
3. On a cluster where no operator edit has been made, confirm the rendered node
   configs are **byte-identical** to the pre-feature baseline (existing
   golden/determinism tests over a seeded-from-config fixture).

## Scenario E — audit + secrets

1. After each successful write, confirm an audit record exists (actor, node id, change
   kind) and contains **no** TLS key material.
2. Confirm `GET …/nodes/{id}` returns `tls_key_path` as a path only.

## Target topology acceptance (SC-001)

Using only the API/UI (zero config-file edits, zero restarts): give `iris-1` a
submission listener on `10.1.111.81`, give each node an `inbound-mx` listener on its own
public IP, and make `iris-2` own a chosen public egress IP. Confirm each node's rendered
policy reflects its own binds and egress within one reconcile interval.
