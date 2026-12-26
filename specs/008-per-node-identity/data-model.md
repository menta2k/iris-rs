# Phase 1 Data Model: per-node cluster identity

> **Superseded by the consolidation revision** (see `spec.md` → "Revision —
> consolidated into existing resources"). The authoritative model is now:
> - `listeners.node_id text` (migration 0021) — `NULL` = all nodes, else the one
>   node that binds it. The renderer keeps all-nodes + this-node listeners.
> - `vmtas.owner_node text` (migration 0021) — the node that binds this egress
>   IP; replaces the registry `owned_egress_ips` list (now derived from VMTAs).
> - `cluster_nodes.proxy_endpoint` — unchanged; the only operator-set per-node
>   fact, edited via `PUT /cluster/nodes/{id}/proxy`.
>
> The registry's `listeners`/`owned_egress_ips` columns remain for first-boot
> seeding but are no longer read by the renderer. The original model below is
> kept for history.

Reuses existing entities and the `cluster_nodes` table; no new tables or columns.

## Entities

### ClusterNode (registry row — `cluster_nodes`, authoritative)

`crates/iris-core/src/entity.rs` (ClusterNode) ↔ `cluster_nodes` (migration 0012).

| Field | Type | Owner | Notes |
|-------|------|-------|-------|
| `node_id` | text (PK) | node | Stable cluster identifier. |
| `status` | text | node | `active \| catching_up \| conflict \| down`; reconcile owns it. |
| `listeners` | jsonb → `Vec<Listener>` | **operator (seed from config)** | Edited via `PUT …/listeners`. |
| `owned_egress_ips` | jsonb → `Vec<String>` | **operator (seed from config)** | Edited via `PUT …/egress`. |
| `proxy_endpoint` | text (nullable) | **operator (seed from config)** | `host:port` peers hop for this node's IPs; edited via `PUT …/egress`. |
| `hostname` | text | config | Out of scope to edit; stays config-authoritative. |
| `spool_paths` | jsonb | config | Out of scope to edit; stays config-authoritative. |
| `adopted_epoch` / `adopted_checksum` / `policy_format_supported` / `last_seen` | — | node | Reconcile/liveness bookkeeping; untouched by operator writes. |

**Authority rule (new)**: on registration (`upsert_identity`), identity fields
(`listeners`, `owned_egress_ips`, `proxy_endpoint`) are written only on **first
insert**; on conflict they are preserved (registry wins). `hostname`, `spool_paths`,
`policy_format_supported`, `last_seen` continue to update from config on every
registration.

### Listener (element of `ClusterNode.listeners`)

`crates/iris-core/src/entity.rs` (Listener). Fields (all operator-editable here):

| Field | Type | Validation |
|-------|------|-----------|
| `id` | Uuid | server-assigned if absent |
| `name` | String | non-empty, unique within the node |
| `kind` | String | `inbound-mx \| submission` |
| `bind` | String | parses as an IP address |
| `port` | i32 | `1..=65535`; `bind:port` unique within the node |
| `hostname` | String | EHLO/MX hostname announced |
| `relay_allowlist` | Vec<String> | each a valid CIDR/host |
| `tls_enabled` | bool | — |
| `tls_cert_path` / `tls_key_path` | String | node-local paths; **never carries key material** |
| `require_auth` | bool | submission auth |
| `max_message_size` | i64 | ≥ 0 |
| `allowed_from_domains` | Vec<String> | each a valid domain (reuse `is_valid_domain`) |
| `enabled` | bool | — |

### NodeRegistration (startup proposal → seed)

`crates/iris-core/src/entity.rs` (NodeRegistration), built by `bin/iris` from
`cluster.identity`. Unchanged shape; now used only to **seed** on first registration.

## Operations (NodeRegistryRepository — `crates/iris-core/src/repo.rs`)

| Method | New? | Behavior |
|--------|------|----------|
| `upsert_identity(reg)` | changed | Seed identity on insert; **preserve** identity fields on conflict (see authority rule). |
| `get(node_id)` / `list()` | reuse | Read for the GET endpoints and reconcile. |
| `owner_of_ip(ip, exclude)` | reuse | Egress-ownership conflict check. |
| `set_listeners(node_id, Vec<Listener>)` | **new** | Operator write; replaces the node's listener set. |
| `set_egress(node_id, Vec<String>, Option<String>)` | **new** | Operator write; sets owned egress IPs + proxy endpoint. |
| `set_status` / `set_adopted` | reuse | Reconcile bookkeeping (unaffected). |

## State / lifecycle

1. **First boot**: node registers → `upsert_identity` inserts → identity seeded from
   config; `status = catching_up`.
2. **Operator edit**: `PUT …/listeners` or `…/egress` on the leader → validated →
   `set_listeners` / `set_egress` writes the registry.
3. **Propagation**: the target node's next reconcile reads its own row
   (`node_identity()`), renders, installs, records `adopted_*` — no restart.
4. **Node restart**: re-registers → `upsert_identity` conflict path → identity
   preserved (operator edits survive).

## Invariants

- Each egress IP is owned by at most one node (`owner_of_ip` guard).
- `bind:port` unique within a node.
- No-override cluster (identity == seeded-from-config, no operator edit) renders
  byte-identically to pre-feature output.
- No secret material in `listeners` payloads beyond key **paths**.
