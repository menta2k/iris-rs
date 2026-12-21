# Clustering & High Availability

iris-rs runs single-node by default. Spec `002-cluster-ha` adds an **opt-in**
N-node cluster mode (default 3) where each node runs iris + kumod + a Valkey
member, with Postgres on one node. The goals: mail keeps flowing and no
observability event is lost even when the Postgres node dies, and exactly one
node applies configuration, chosen by a Postgres-independent consensus.

Single-node deployments are unaffected — set none of the variables below and
iris-rs behaves exactly as before (a permanent-leader shim, no peers, no quorum).

## Enabling cluster mode

Per node (env overrides; YAML keys under `cluster:` also work):

| Variable | Meaning |
|---|---|
| `IRIS_CLUSTER_ENABLED` | `true` to join a cluster (default `false`). |
| `IRIS_CLUSTER_NODE_ID` | This node's stable id, e.g. `iris-1`. |
| `IRIS_CLUSTER_PEERS` | All members as `id@host:port`, comma-separated (self included). |
| `IRIS_CLUSTER_BIND` | Internal Raft RPC bind address, e.g. `0.0.0.0:7000`. |
| `IRIS_CLUSTER_SECRET` | Shared secret for HMAC-authenticated inter-node RPC. From a secret manager, never source. |
| `IRIS_CLUSTER_DATA_DIR` | Per-node Raft store (redb) dir. Must be writable. |
| `IRIS_REDIS_CLUSTER` | `true`; then `IRIS_REDIS_ADDR` is a comma-separated list of Valkey cluster seed nodes. |

## How it works

- **Leadership — Raft (openraft).** Nodes elect a single leader over an
  authenticated RPC channel. Leadership does **not** depend on Postgres, so
  losing the Postgres node does not block election or failover. Only the
  quorum-backed leader applies configuration; followers refuse with `409`. A
  node on the minority side of a partition has no leader and also refuses
  (no split-brain), while still serving reads, accepting mail, and buffering
  events.
- **Fenced apply.** The apply path commits a monotonic epoch (= the Raft term)
  to `config_state.epoch` via compare-and-set. A leader deposed between the
  leadership check and the write is fenced out, because its older term fails the
  CAS — so there is never a double-apply across a failover.
- **Postgres-independent data plane.** Message acceptance/routing serve from the
  applied on-disk policy and the Valkey suppression cache, never a synchronous
  Postgres read. Injection auth is served from a Valkey write-through cache, so
  injection keeps authenticating known credentials during a Postgres outage.
- **Durable event buffer.** Ingest workers consume Valkey Streams via consumer
  groups and **XACK only after the Postgres write succeeds**. While Postgres is
  down, unacked entries stay in the pending-entries list (the clustered Valkey is
  the buffer) and are redelivered and persisted on recovery. Persistence is
  idempotent (mail on `kumo_id`, DMARC on `report_id`, rspamd on `message_id`),
  so redelivery is exactly-once.
- **Postgres topology.** A single Postgres instance plus the event buffer
  satisfies the no-loss requirement; the control plane is read-only while
  Postgres is down (mail flow and event capture continue). Replicated/HA Postgres
  (e.g. Patroni) is an optional, orthogonal operator add-on.

## Operator visibility

`GET /api/v1/cluster/status` (permission `cluster:read`) reports the leader,
term, quorum, and per-node health; `GET /api/v1/cluster/buffer` reports the
event-sync backlog. The **Cluster Health** page in the UI (Operations) surfaces
both.

## Validating locally

A Docker harness brings up the full topology (3 iris + 6-node Valkey cluster +
Postgres + haproxy):

```sh
docker compose -f tests/e2e-cluster/docker-compose.cluster.yml up -d --build
bash tests/e2e-cluster/smoke.sh            # leadership + login + inject
bash tests/e2e-cluster/smoke.sh v1         # kill the Postgres node, injection keeps working
bash tests/e2e-cluster/v2_buffer_sync.sh   # buffer-and-sync, exactly once
bash tests/e2e-cluster/v3_leader_failover.sh
bash tests/e2e-cluster/v4_valkey_failover.sh
```

See `tests/e2e-cluster/PLAN.md` for the scenario matrix.
