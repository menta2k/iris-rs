# Phase 0 Research: per-node cluster identity (listeners + egress)

All decisions below are grounded in the current code; file references are relative
to the repo root.

## D1 — Where is a node's render identity sourced today?

**Decision**: Reuse the existing registry-driven render path unchanged.

**Finding**: `crates/iris-workers/src/config_reconcile.rs::node_identity()` (≈L248–273)
builds the node's `NodeIdentity` by calling `self.registry.get(&self.node_id)` for its
own `cluster_nodes` row (`listeners`, `owned_egress_ips`) and builds the
`egress_owner_map` from every *other* node's row, then `render_for_node(&snapshot,
&identity)` renders. This runs every reconcile cycle (~5s).

**Implication**: "registry authoritative at render" (FR-005) and "applies without
restart" (FR-007) are already satisfied. An operator edit that lands in the registry
is picked up and re-rendered on the next reconcile with **no code change** to the
worker or renderer.

**Alternatives rejected**: Pushing identity from the API to each node directly — the
reconcile poll already is the propagation vehicle (spec 003); adding a push path would
duplicate it.

## D2 — The one semantic change: registration must seed identity once

**Decision**: Change `PgNodeRegistryRepository::upsert_identity` so that, on
`ON CONFLICT (node_id)`, it **does not overwrite** `listeners`, `owned_egress_ips`, or
`proxy_endpoint` (registry/operator value wins); it keeps updating liveness
(`last_seen`), `policy_format_supported`, and the config-owned `hostname`/`spool_paths`
(out of scope for operator editing, so they stay config-authoritative). First insert
still seeds identity from the node's config.

**Finding**: Today `crates/iris-db/src/repo/cluster.rs::upsert_identity` (≈L52) does
`ON CONFLICT DO UPDATE SET listeners = EXCLUDED.listeners, owned_egress_ips =
EXCLUDED.owned_egress_ips, proxy_endpoint = EXCLUDED.proxy_endpoint, …` — i.e. every
node restart overwrites identity from its config file. That is exactly what defeats
operator edits.

**Implication**: This is the crux change for FR-005/FR-006. Seed-once preserves
byte-identical behavior for no-override clusters (first seed == config == today), so
FR-011 holds.

**Alternatives rejected**: A separate `seeded` boolean column — unnecessary; "insert
seeds, conflict preserves identity" expresses seed-once without a new column or
migration.

## D3 — Operator write surface

**Decision**: Add registry methods `set_listeners(node_id, listeners)` and
`set_egress(node_id, owned_egress_ips, proxy_endpoint)` (operator intent; these DO
overwrite), and expose them via new leader-only endpoints. Keep `upsert_identity` as
the seed-once registration path.

**Finding**: `NodeRegistryRepository` (`crates/iris-core/src/repo.rs:342`) already has
`upsert_identity`, `get`, `list`, `owner_of_ip`, `set_status`, `set_adopted`. The new
operator writes are additive sibling methods.

**Endpoints** (under the existing `/api/v1/cluster` group in `iris-api`):
- `GET  /api/v1/cluster/nodes` — list nodes + identity (`cluster:read`).
- `GET  /api/v1/cluster/nodes/{id}` — one node's identity (`cluster:read`).
- `PUT  /api/v1/cluster/nodes/{id}/listeners` — replace that node's listeners (`cluster:write`).
- `PUT  /api/v1/cluster/nodes/{id}/egress` — set owned egress IPs + proxy endpoint (`cluster:write`).

## D4 — Leader-only writes and operator UX (FR-010)

**Decision**: Writes are leader-only, returning `409` with a leader hint when sent to a
follower — identical to the existing `register_node` and config-apply behavior. The
admin UI already reaches the cluster through a **leader-following** balancer (the
`/api/v1/cluster/leader-health` probe used by HAProxy / the Cloudflare LB), so operator
writes land on the leader in practice; FR-010's "transparently satisfied by the
authoritative node" is met operationally without a new forwarding path.

**Finding**: `register_node` (`crates/iris-api/src/handlers/cluster.rs:220`) requires
`Permission::ClusterWrite`, checks `leadership.state()`, and returns `409` with a
`current leader: …` hint on a follower. Reuse this guard verbatim for the new writes.

**Alternatives rejected**: Inter-node write forwarding — more moving parts; the
leader-following ingress already solves routing for the admin surface, and matching
apply/register semantics keeps the model consistent. (Can be added later if an
operator hits a follower directly.)

## D5 — Validation + conflict detection

**Decision**: Validate at the API boundary before any write:
- `bind` parses as an IP address; `port` in `1..=65535`; `kind ∈ {inbound-mx,
  submission}`; `name` non-empty; no two listeners on the node share the same
  `bind:port`.
- Each egress IP parses as an IP; `proxy_endpoint` is a valid `host:port` (or empty);
  for every added egress IP, `registry.owner_of_ip(ip, exclude = node_id)` must be
  `None`, else reject as an ownership conflict (FR-009) — reusing the existing
  leader-side uniqueness mechanism.

**Finding**: `owner_of_ip(ip, exclude)` already exists for exactly this. Listener
field validation mirrors the existing outbound-listener validators
(`handlers/outbound.rs`, e.g. `is_valid_domain`).

## D6 — Secrets, determinism, audit

**Decisions**:
- TLS key material stays referenced by node-local path (`tls_key_path`), never sent
  into rendered policy/audit/snapshot — unchanged from today's Listener handling
  (FR-012).
- No-override clusters must render byte-identically: assert with the existing
  golden/determinism render tests over a seeded-from-config fixture (FR-011).
- Every write is audited via the existing audit helper: actor, node id, what changed
  (listener set / egress set), without secret values (FR-014).

## D7 — Config schema

**Decision**: No change to `NodeIdentityConfig` (`iris-config`). Config remains the
first-boot seed for listeners/egress and the ongoing source for hostname/spool. Document
(user-facing) that after first registration, listener/egress edits are made in the UI,
not the config file.

## Open questions

None. All NEEDS CLARIFICATION from the spec were pre-decided (authority model, scope).
