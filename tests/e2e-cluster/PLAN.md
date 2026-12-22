# iris-rs multi-node e2e cluster harness — plan

Status: **draft / Phase 0**. Owner decisions captured 2026-12-21.

## Goal

Exercise iris-rs as a **3-node deployment behind a sharded Valkey Cluster**, proving:

1. **Redundancy / HA** — the system keeps ingesting logs and serving the API when a
   Valkey master fails over and when an app node dies, and the single-writer
   control plane hands off correctly.
2. **Mail routing** — injected messages are classified into a mailclass and pinned
   to the right egress (VMTA) by routing rules, and the resulting delivery / bounce /
   feedback events flow through Redis Streams into TimescaleDB and the UI.

## Agreed decisions

| Topic | Decision |
|---|---|
| Valkey topology | **True Valkey Cluster**: 3 masters + 3 replicas (6 nodes), sharded. |
| iris-redis | Requires **cluster support** (in progress — single-node stays default). Harness depends on that landing. |
| kumod (MTA) | **Stub mode** first (deterministic, no real SMTP); a real-kumod sink per node is a later optional phase. |
| Control plane | Single **writer** for config apply; other nodes read-only until failover. Test the handoff. |
| Storage | TimescaleDB single instance for Phase 1; primary+replica is a later option. |
| Host | **Phase 1 = local Docker Compose.** Phase 2 = multi-host on the provided Proxmox/KVM for real network partitions. |

## Topology (Phase 1, Docker Compose)

```
            ┌─────────────┐
   client → │  haproxy    │ → round-robins /api to app nodes
            └─────────────┘
               │   │   │
          ┌────┘   │   └────┐
       iris-1    iris-2    iris-3        (3 × iris-rs; one is the config writer)
          │  stub kumod per node (or shared stub)
          └───────┬───────────────┘
        ┌─────────┴───────────┐
   Valkey Cluster (6)     TimescaleDB
   vk-m1 vk-m2 vk-m3
   vk-r1 vk-r2 vk-r3
```

- Each `iris-N` gets `IRIS_REDIS_CLUSTER=true` and `IRIS_REDIS_ADDR` = the 3 master
  seed nodes (comma-separated). Shared `IRIS_SECRET_KEY` / `IRIS_SESSION_SECRET` so
  tokens validate across nodes. One node gets the writer role (mechanism TBD from the
  single-writer design — env flag or leader election; confirm in code).
- Stub mode for kumod + rspamd via the baked `/etc/iris/iris.yaml` (already supported).

## Scenarios

**Script coverage (Phase 1, local Docker):** `smoke.sh` (login + inject + leadership;
`smoke.sh v1` = Postgres-node kill), `v2_buffer_sync.sh` (no-loss buffer replay across a PG
outage), `v3_leader_failover.sh` (R3), `v4_valkey_failover.sh` (R1), `v5_appnode_loss.sh`
(R2), `v6_partition.sh` (R5). These are run manually against a live `docker compose up`; CI
only lints the compose file (`config -q`), it does not stand the cluster up. Not yet
covered: R4 (cross-slot — an `iris-redis` unit concern) and M1–M4 (mail routing — findings
collected in `../../docs/original-iris-mail-routing-e2e.md` to seed them).

### Redundancy
- **R1 — Valkey master failover.** ✅ `v4_valkey_failover.sh`. Start a steady inject →
  log-stream ingest. `docker kill` a master mid-ingest; a replica is promoted. Assert: no
  lost acknowledged messages, ingest resumes within N seconds, no duplicate persistence
  (consumer-group offsets hold).
- **R2 — App node loss.** ✅ `v5_appnode_loss.sh`. Kills a *follower* iris node under
  API + inject load through haproxy. Asserts: API stays available via the other two once
  haproxy ejects the dead backend (transient-window failures are clean, never hangs); the
  mail plane keeps accepting injects (202); the **leader is undisturbed** (losing a
  non-writer node does not move the writer — this is what separates R2 from R3/V3); the
  node rejoins cleanly as a follower. Verified green locally 2026-12-22.
- **R3 — Writer failover.** ✅ `v3_leader_failover.sh`. Kill the config-writer (leader) node
  while a config apply is pending. Assert: writer role moves (or writes are correctly refused
  until it does); no partial/corrupt applied config; checksum/apply invariant holds; the
  restarted old leader rejoins fenced.
- **R4 — Cross-slot safety.** Confirm stream keys are single-slot (or hash-tagged) so
  XREADGROUP/XADD never hit CROSSSLOT in the sharded cluster. (Driven by the iris-redis change.)
- **R5 — network partition + split-brain avoidance.** ✅ `v6_partition.sh`. Isolates the
  leader with `docker network disconnect` (not a kill); asserts the majority re-elects at a
  higher term within 60s, the isolated minority (1/3) cannot hold quorum (no split-brain),
  and on `docker network connect` the old leader rejoins and the cluster converges to a
  single leader. Verified green on a fresh cluster 2026-12-22 (iris-1 isolated → iris-2
  elected term 3 → converged). A single Proxmox dev node can only *simulate* partitions
  between guests, so this runs equally on local Docker; true cross-physical-host partition
  (original R5/Phase-2 intent) still needs multi-host hardware.
  - **Finding:** openraft 0.9 runs here *without pre-vote*, so a node isolated repeatedly
    (several partition cycles against one long-lived cluster) inflates its term and can get
    stuck looping as a candidate while the majority stays healthy. One clean cycle recovers;
    recreate the cluster between runs. **Follow-up:** evaluate enabling openraft pre-vote to
    prevent a flapping/partitioned node from disrupting a stable term.

### Mail routing
- **M1 — Classify + pin egress.** Create a routing rule (match recipient domain →
  mailclass + egress pool/VMTA) via the API. Inject a message through the injection API.
  Assert the stub delivery event carries the expected mailclass and egress VMTA.
- **M2 — Bounce / DSN.** Inject a message the stub marks as a hard bounce. Assert a bounce
  row + DSN handling + suppression-list entry appear.
- **M3 — Feedback / DMARC.** Feed a synthetic ARF / DMARC event onto the respective
  stream; assert it lands in the reports views.
- **M4 — Dashboard counters.** After M1–M3, assert the dashboard summary counts move.

## Test driver

- Language: prefer a Rust integration-test binary under `tests/e2e-cluster/` using the
  existing `iris-testkit` helpers + an HTTP client, OR a thin shell/pytest harness that
  drives the API + `docker` for fault injection. (Decide when building.)
- Fault injection: `docker kill` / `docker network disconnect` for Phase 1; Proxmox VM
  stop + firewall rules for Phase 2.
- Determinism: stub kumod/rspamd make delivery outcomes scriptable.

## Phases

1. **Cluster support in iris-redis** — *in progress (separate agent).* Blocks everything.
2. **Local Docker harness** — compose file (3 app + 6 Valkey + TSDB + haproxy), bootstrap,
   smoke test (login + inject + one delivery event).
3. **Redundancy scenarios** R1–R4 locally.
4. **Mail-routing scenarios** M1–M4 locally.
5. **Proxmox/KVM multi-host** — R5 + realistic partitions. *Needs host access + credentials.*

## Open items for the owner

- **Proxmox/KVM access** for Phase 5: host URL, API-token vs SSH, and whether VMs can be
  created/destroyed freely or must stay in a named pool.
- **Single-writer mechanism**: confirm how the writer node is selected (static env flag vs
  leader election) — determines R3.
- **Real kumod** sink: wanted eventually, or is stub-only sufficient?
