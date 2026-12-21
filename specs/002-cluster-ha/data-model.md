# Phase 1 Data Model: Cluster High Availability

Two kinds of state: **Raft-replicated cluster metadata** (per-node embedded store, never Postgres)
and **schema deltas to existing Postgres tables** (fencing epoch + idempotency ids). No event or
secret data is added to the Raft store.

## A. Raft-replicated cluster metadata (embedded store, not Postgres)

### ClusterNode
The participating iris-rs instance.
- `node_id` (stable, unique; from config) — newtype `NodeId`
- `address` (internal RPC endpoint)
- `role` (enum: `Leader` | `Follower` | `Learner`) — derived from Raft, not stored by hand
- `membership_status` (enum: `Voting` | `Joining` | `Left`)
- `last_seen` (heartbeat recency; for health view)

### LeadershipTerm
The fenced grant of config-apply authority.
- `term` (monotonic `u64`) — newtype `Term`; **the fencing token**
- `leader_id` (`NodeId`)
- Invariant: at most one leader per term; a higher term supersedes lower (illegal to treat a stale
  term as current — encoded so it is unrepresentable).

### MembershipView / Quorum
- `members` (set of voting `NodeId`)
- `quorum_size` (⌊n/2⌋+1)
- `has_quorum` (bool) — gates leadership; false ⇒ no applier (US3 edge case)

### AppliedConfigMarker (replicated copy of the commit point)
- `config_epoch` (`u64`, == the `Term` at apply time)
- `config_checksum` (the deterministic policy checksum, Principle V)
- Lets a newly elected leader know the last committed config without Postgres.

> The Raft **log** and **snapshots** persist to a per-node embedded KV (redb/sled). It stores only
> the above metadata — no mail events, no secrets.

## B. Postgres schema deltas (migration `00NN_cluster.sql`)

### `config_state` — add fencing epoch
- **New column** `epoch BIGINT NOT NULL DEFAULT 0`
- Apply is a compare-and-set: a new applied-config row commits only if
  `new.epoch = current_raft_term AND new.epoch > max(existing.epoch)` (D4).
- Preserves the existing checksum/applied-config columns and their meaning (Principle V).
- Single-node: epoch increments trivially under the permanent-leader shim (D8).

### Event hypertables — idempotency key
For each ingested event table — `mail_records`, `bounce_records`, `dmarc_reports`/`dmarc_records`,
`feedback_reports`, `dsn_messages`, `rspamd_filter_results`, `audit_entries`, `worker_error_logs`,
`monitoring_probe_events`:
- Ensure a **stable `event_id`** column (KumoMTA event id where available; else deterministic hash
  of immutable envelope fields) with a **UNIQUE index** compatible with the TimescaleDB partitioning
  column (unique index must include the hypertable's time partition column).
- Writes become **upsert** (`ON CONFLICT (event_id, <partition col>) DO NOTHING`, or `DO UPDATE` for
  late enrichment only). This is the exactly-once guarantee for replay (D3, FR-006).
- Where a table already has a natural unique key, reuse it; add `event_id` only where none exists.

> No new Postgres tables are strictly required by the core feature. The cluster-health view (US6) is
> a **projection**, computed from Raft metadata + live Valkey PEL metrics at request time — not a
> stored table.

## C. Buffer / sync (not a table — a view over Valkey)

### BufferedEvent (logical)
A stream entry pending acknowledgement.
- Identity: `(stream, group, entry_id)` + the event's `event_id`
- Lives in the Valkey consumer-group **PEL** until its Postgres upsert succeeds (D2).

### SyncCheckpoint (logical)
- The consumer group's acknowledged position per stream; implicit in Valkey (`XACK`/PEL), surfaced
  as a metric. Resumable + idempotent replay needs no separate stored checkpoint.

### BufferBacklog (health metric)
- `pending_count` (sum of PEL depth across ingest streams)
- `oldest_pending_age` (age of the oldest unacked entry)
- Drives alerting + backpressure (FR-007) and the health view (US6/FR-021).

## Configuration (new `iris-config` fields, cluster block)

- `cluster.enabled` (bool, default **false** — single-node default, D8)
- `cluster.node_id` (string)
- `cluster.peers` (list of `node_id@address`)
- `cluster.bind` (internal RPC bind address)
- `cluster.secret` (shared cluster secret / mTLS material — from env/secret manager, never source; D7)
- Env overrides follow the existing `IRIS_*` convention (e.g. `IRIS_CLUSTER_ENABLED`,
  `IRIS_CLUSTER_NODE_ID`, `IRIS_CLUSTER_PEERS`, `IRIS_CLUSTER_SECRET`). Valkey cluster reuses the
  already-added `IRIS_REDIS_CLUSTER` + comma-separated `IRIS_REDIS_ADDR` seeds.

## State transitions (leadership)

```
Follower ──(wins election, quorum present)──▶ Leader(term=T)
Leader(T) ──(loses quorum / sees higher term T')──▶ Follower   # fenced: apply CAS on T now fails
Follower/Leader ──(quorum lost)──▶ no-leader (mail + buffering continue; applies refused)
no-leader ──(quorum restored)──▶ election ──▶ Leader(term=T'')
```
Config apply is permitted only in `Leader(term=T)` with `has_quorum`, and commits only via the
`config_state.epoch` CAS on `T`.
