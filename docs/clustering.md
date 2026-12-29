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
  (e.g. Patroni) is an optional, orthogonal operator add-on. Without another service, one
  node can hold [a standby copy](standby-database.md).

## Configuration propagation (spec 003)

A config change applied on the leader reaches every node's kumod. The model is
`rendered(node) = render(shared_desired_state ⊕ node_identity)` across three
planes — shared desired state, per-node identity (listeners, owned egress IPs,
proxy endpoint), and secret material (DKIM keys). The full design rationale is in
[cluster-config-propagation-eval.md](./cluster-config-propagation-eval.md); the
node-relative egress mechanism (owned IP binds directly, others hop the owner's
SOCKS5 proxy) is in [cluster-egress-kumo-proxy.md](./cluster-egress-kumo-proxy.md).

**Apply is a publish (behavior change in cluster mode).** With clustering enabled,
`POST /kumo-config/apply` on the leader no longer installs to the leader's kumod
inline. It renders, lint-gates, commits a monotonic epoch (= Raft term), and
**writes the shared snapshot to Postgres `config_state`** — the single source of
truth. The response is `{"status":"published","epoch":N}`. Every node (the leader
included) then converges via its reconcile loop: on a Valkey "kick" (channel
`iris.config.kick`) or a periodic tick, it reads `config_state`, and if the epoch
advanced it materializes its DKIM key files locally (`0600`), renders its own
policy from the shared snapshot + its registered identity, and installs it
(reload if only content changed; a restart if its listener/init block changed).
Restart-class installs roll out one node at a time, health-checked, halting if a
node fails to return healthy. **Single-node (clustering off) is unchanged:** apply
still renders, records, and installs inline — no publish, reconcile, registry, or
rollout.

Config changes are **refused while Postgres is offline** (503): the `config_state`
write is the precondition and gates any kumod mutation, so a refused apply touches
nothing and mail keeps flowing from the on-disk policy.

Each node self-registers its identity (listeners, hostname, spool paths, owned
egress IPs, proxy endpoint) via `POST /api/v1/cluster/nodes/register` (leader-only;
`cluster:write`); the leader rejects two nodes claiming the same egress IP.

## Operator visibility

`GET /api/v1/cluster/status` (permission `cluster:read`) reports the leader,
term, quorum, and per-node health. In cluster mode it also reports the published
epoch/policy format, each node's adopted epoch + checksum and derived config state
(`in_sync` / `catching_up` / `incompatible` / `conflict`), and the rollout view
(which node is restarting, whether a rollout is halted). `GET /api/v1/cluster/buffer`
reports the event-sync backlog. The **Cluster Health** page in the UI (Operations)
surfaces these.

`GET /api/v1/workers` (permission `worker-logs:read`) and the **Workers** page show
the background workers of every node and what is waiting on the event streams:

- `running`: fine. `waiting`: it failed and will retry within 30 seconds; the last
  error says why. `stalled`: no sign of life for a minute, so it hangs or its node
  died. `stopped`: its node was shut down on purpose.
- *Waiting* events were not read yet, *unacknowledged* ones were read but not stored
  yet, and those *set aside* can never be stored; they are kept in
  `<stream>.deadletter`, about 10,000 at most.
- A node that has been silent for a week is no longer listed.

`GET /api/v1/metrics` (permission `cluster:read`) has the same for monitoring:

| Metric | Suggested alert |
|--------|-----------------|
| `iris_worker_up{node,worker}` | 0 for 2 minutes |
| `iris_worker_restarts_total{node,worker}` | increases steadily |
| `iris_stream_waiting{stream}`, `iris_stream_unacknowledged{stream}` | keeps growing |
| `iris_stream_oldest_age_seconds{stream}` | above 600 (a bounce may wait 5 minutes for the record of its message) |
| `iris_suppression_sync_pending` | above 0 for 5 minutes |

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
bash tests/e2e-cluster/v6_suppression_import.sh  # spec 009: imports from every primary (own containers)
bash tests/e2e-cluster/v5_config_propagation.sh  # spec 003: propagation, egress, DKIM, rolling restart, PG-outage refusal
```

See `tests/e2e-cluster/PLAN.md` for the scenario matrix.
