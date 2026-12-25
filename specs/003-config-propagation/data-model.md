# Phase 1 Data Model: Cluster-wide Configuration Propagation

Entities, fields, and constraints. This is the canonical source for field constraints cited by
`tasks.md`. New/changed persistence lands in migration `0012_config_propagation.sql`.

## Changed: `config_state` (singleton) — now the shared snapshot + epoch + policy format

The existing singleton gains the fields that make it the propagation source of truth (research D1/D3).

| Field | Type | Constraints | Notes |
|---|---|---|---|
| `id` | int | PK, always `1` | singleton (existing) |
| `content` | text | not null; default `''` | rendered policy of the LEADER's own render (preview/reference); nodes re-render locally (existing field, semantics narrowed) |
| `snapshot` | jsonb | not null; default `'{}'` | **NEW** — the serialized shared `ConfigSnapshot` (desired state sans node identity) that every node renders from |
| `checksum` | text | not null | checksum of `snapshot` (shared-state identity), not of any one node's rendered policy |
| `init_checksum` | text | not null | dual checksum of the init/listener-shaped portion; drives reload-vs-restart per node (existing) |
| `epoch` | bigint | not null; monotonic non-decreasing; `>= 0` | **config epoch** == leader term at publish (existing from 0010; now also the propagation cursor) |
| `policy_format` | int | not null; `>= 1` | **NEW** — min renderer/template version required to render `snapshot` (research D3) |
| `applied_at` | timestamptz | not null | existing |
| `applied_by` | text | not null | existing (actor email) |

**Rules**:
- A publish writes `snapshot`, `checksum`, `epoch` (via the existing epoch CAS), and `policy_format`
  atomically; `epoch` only ever increases (per-node fencing, FR-005).
- `snapshot` MUST NOT contain node identity (listeners move out, §Node) or secret material (only DKIM
  signer *definitions* with `key_path`, never key bytes — FR-019).

## New: `cluster_nodes` (node registry — plane ②)

One row per cluster member; self-declared by the node, validated+persisted by the leader (research D5).
Part of shared state read by all nodes for node-relative egress (D7) and status.

| Field | Type | Constraints | Notes |
|---|---|---|---|
| `node_id` | text | PK; non-empty; stable node name (e.g. `iris-1`) | matches the leadership/Raft node name |
| `status` | text | enum: `active` \| `catching_up` \| `conflict` \| `down` | `conflict` when registration rejected (FR-015) |
| `listeners` | jsonb | not null; array of `{bind, port, role}` | node-scoped listeners (moved out of `config_state.snapshot`); `bind` a valid host/IP, `port` 1–65535 |
| `hostname` | text | not null; non-empty | this node's MX/EHLO identity |
| `spool_paths` | jsonb | not null; default `{}` | `{data, meta}` paths (node-local) |
| `owned_egress_ips` | jsonb | not null; array of IP strings; each a valid IP; **globally unique across rows** | self-declared fact; drives the egress owner map (D7) |
| `proxy_endpoint` | text | nullable; `host:port` when present | this node's SOCKS5 proxy for its owned IPs; required if any other node must reach its IPs |
| `adopted_epoch` | bigint | not null; default `0`; `>= 0` | last `config_state.epoch` this node has fully adopted (FR-024) |
| `adopted_checksum` | text | not null; default `''` | checksum this node adopted; drift = `!= config_state.checksum` |
| `policy_format_supported` | int | not null; `>= 1` | max policy format this node's binary can render (D3) |
| `last_seen` | timestamptz | not null | heartbeat/registration time |

**Constraints & rules**:
- `owned_egress_ips` entries are **globally unique**: the leader rejects a registration that claims an IP
  already owned by another `active` node and sets the rejected node's `status = conflict`, surfaced in
  `/cluster/status` (FR-015). Enforced by validation + a uniqueness check (an exclusion/unique index over
  the flattened IPs or a validated application-level check).
- A node may update its own facts on re-registration (owned IPs, binds, hostname, proxy) but a
  registration payload MUST NOT carry operator intent (pool membership, routing); those live only in the
  shared snapshot and are never written by a node registration (FR-016).
- `adopted_epoch`/`adopted_checksum`/`status` are written by the node itself (its reconcile result);
  identity facts are written only through the leader-validated registration.

## New: Secret materialization record (plane ③)

Reuses the existing encrypted secret store (`iris-secrets`, AES-GCM, in Postgres). No plaintext column is
added anywhere. The only new persisted link is the association a DKIM signer already has to its secret.

| Concept | Representation | Constraints |
|---|---|---|
| DKIM private key | existing encrypted secret row (ciphertext, nonce, aad) | generated once centrally (D6); never decrypted into any log/response/cross-node payload (FR-019) |
| Signer → key link | `dkim_signers` row references the secret id + `key_path` | one key per `(domain, selector)`; `key_path` is where the node materializes the file |
| Materialized file (per node) | on-disk file at `key_path`, mode `0600` | NOT in the DB; written by the node at adopt time (FR-018); absence blocks activation of the referencing policy (FR-021) |

**Rules**:
- Rotation = create a new `(domain, selector)` key, provision (materialize) on every node, THEN publish
  the snapshot that references the new selector (FR-020) — a two-step ordering enforced by the publish/
  reconcile sequence, not by a new table.

## Changed: `ConfigSnapshot` (in-memory, `iris-core/src/snapshot.rs`)

- **Gains** `epoch: u64` and `policy_format: u32` (serialized into `config_state.snapshot`/columns).
- **Loses** `listeners` as shared state — listeners become node-scoped (sourced from `cluster_nodes` for
  the rendering node). The renderer takes a `NodeIdentity` parameter (below).
- Remains deterministically sortable (existing `sorted()` contract) so identical shared state yields a
  byte-identical *shared* checksum.

## New: `NodeIdentity` (in-memory render parameter — plane ②)

The per-node input the renderer combines with the shared snapshot (research D2).

| Field | Type | Notes |
|---|---|---|
| `node_id` | String | this node |
| `listeners` | `Vec<Listener>` | this node's listeners (bind/port/role) |
| `hostname` | String | MX/EHLO identity |
| `spool_paths` | `{data, meta}` | node-local spool |
| `owned_egress_ips` | `Vec<IpAddr>` | which egress IPs this node binds directly |
| `egress_owner_map` | `Map<IpAddr, ProxyEndpoint>` | from `cluster_nodes`: for IPs this node does NOT own, the owner's proxy to hop |

`rendered_policy = render(shared_snapshot, node_identity)`. For each egress IP: owned → `source_address`;
else → `socks5_proxy_server = egress_owner_map[ip]` (D7).

## Changed: `Listener` and `Vmta` entities

- **`Listener`** (`entity.rs`): conceptually moves from a global config entity to a **node-scoped** one
  (carried in `cluster_nodes.listeners` / `NodeIdentity`), not in the shared snapshot. Fields unchanged
  (`bind`, `port`, `role`).
- **`Vmta`** (`entity.rs`): already has `ip_address` and an optional `proxy_server` (migration 0011). The
  global `proxy_server` decision is **superseded** by node-relative rendering from the egress owner map;
  `proxy_server` may be retained for single-node/back-compat but is not the cluster source of truth for
  direct-vs-proxy.

## State transitions

**Node lifecycle** (`cluster_nodes.status`):

```
(startup) → register with leader
   ├─ accepted      → catching_up ──(adopted_epoch == config_state.epoch & secrets materialized)──► active
   └─ IP conflict   → conflict (surfaced in /cluster/status; operator resolves local config)
active ──(misses heartbeat)──► down ──(re-register)──► catching_up → active
active ──(new epoch published)──► catching_up (adopting) → active
```

**Config epoch** (`config_state.epoch`): strictly non-decreasing; a publish advances it via the epoch CAS
(leader term as fencing token); nodes adopt epoch E only if `E >= adopted_epoch` (FR-005).
