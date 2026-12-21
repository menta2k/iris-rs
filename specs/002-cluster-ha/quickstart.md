# Quickstart & Validation: Cluster High Availability

A run/validation guide for the 3-node cluster. It proves the spec's success criteria against the
local Docker harness. Implementation details live in `tasks.md` + the crates; the harness itself is
drafted in [`tests/e2e-cluster/PLAN.md`](../../tests/e2e-cluster/PLAN.md).

## Prerequisites

- Docker + Docker Compose.
- A build of iris-rs with clustering (the `iris-cluster` crate) and the already-landed Valkey
  Cluster support in `iris-redis`.
- Stub mode for kumod + rspamd (deterministic delivery outcomes, no real SMTP) — baked in the
  harness node config.

## Topology

3 nodes behind haproxy, each running iris + stub-kumod + a Valkey member (3 masters + 3 replicas
form the cluster); Postgres on node-1 only.

```
client ─▶ haproxy ─▶ {iris-1(+pg), iris-2, iris-3}   Valkey Cluster (6)   
```

## Enable cluster mode

Per node (env):

```
IRIS_CLUSTER_ENABLED=true
IRIS_CLUSTER_NODE_ID=iris-1            # unique per node
IRIS_CLUSTER_PEERS=iris-1@iris-1:7000,iris-2@iris-2:7000,iris-3@iris-3:7000
IRIS_CLUSTER_SECRET=<shared cluster secret>     # from env/secret manager, never source (D7)
IRIS_REDIS_CLUSTER=true
IRIS_REDIS_ADDR=vk-1:6379,vk-2:6379,vk-3:6379   # cluster seed nodes
# Postgres, session/secret keys, bootstrap admin: as in docker-compose.full.yml
```

Single-node default (no cluster): set nothing — `IRIS_CLUSTER_ENABLED` defaults false and the node
runs exactly as today (D8).

## Bring up & smoke test

1. `docker compose -f tests/e2e-cluster/docker-compose.cluster.yml up -d`
2. Wait for health: all 3 iris nodes answer through haproxy; `GET /api/v1/cluster/status` shows a
   leader, `term ≥ 1`, `has_quorum: true`, 3 healthy nodes.
3. Log in (bootstrap admin), create a VMTA + a routing rule, apply config on the leader.
4. Inject one message via the injection API; confirm a delivery event appears in `mail_records`.

## Scenario validation (maps to Success Criteria)

> Each scenario is an automated test in `tests/e2e-cluster/`. Run: `<harness test runner>`.

### V1 — DB-node loss, mail keeps flowing → **SC-001, SC-007**
- Start steady injection through haproxy.
- `docker kill` node-1 (the Postgres host).
- **Expect**: injections to iris-2/iris-3 keep succeeding; queued mail keeps delivering; zero
  rejections attributable to Postgres being down. `GET /cluster/buffer` shows `postgres_reachable:
  false` and a growing `pending_count`.

### V2 — No event loss, buffer-and-sync → **SC-002, SC-003**
- Keep injecting during the node-1 outage for several minutes; record the set of event ids produced.
- Restore node-1 (`docker start`).
- **Expect**: `pending_count` drains to 0 within minutes (`draining: true`); every produced event id
  is present in storage **exactly once** (no loss, no duplicates). Re-run with a mid-replay kill of
  a surviving node to prove idempotent resume.

### V3 — Leader failover + fencing → **SC-004, SC-005**
- Note the leader from `/cluster/status`. Start a config apply, then `docker kill` the leader
  mid-apply.
- **Expect**: a surviving node becomes leader within <60 s (`term` increments); the applied-config
  state is consistent (fully applied or cleanly abandoned — never partial; checksum invariant
  holds). When the old leader restarts, its stale apply is **refused** (epoch CAS fails) until it
  rejoins and re-acquires leadership.
- Partition test: `docker network disconnect` one node; **expect** the majority side keeps exactly
  one leader, the isolated node performs zero applies.

### V4 — Valkey member failover → **US5**
- `docker kill` a Valkey master under load.
- **Expect**: a replica is promoted; event bus stays writable/readable; ingestion continues; no
  acknowledged events lost; member rejoins cleanly when restored.

### V5 — Single-node parity → **SC-006**
- Run the existing single-node test + quickstart suites unchanged (clustering off).
- **Expect**: all green, no config changes, behavior identical to the pre-cluster release.

### V6 — Health visibility → **SC-008**
- Query `/cluster/status` + `/cluster/buffer` on a healthy cluster and mid-outage (V1).
- **Expect**: correct leader, per-node quorum/health, and a growing-then-draining backlog; the
  frontend Cluster Health page reflects the same.

## Done when

All of V1–V6 pass in CI against the harness, the single-node suites stay green, and coverage ≥ 80%
per changed crate (Principle III).
