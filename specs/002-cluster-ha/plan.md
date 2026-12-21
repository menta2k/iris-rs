# Implementation Plan: Cluster High Availability

**Branch**: `002-cluster-ha` | **Date**: 2026-12-21 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `/specs/002-cluster-ha/spec.md`

## Summary

Make iris-rs survivable as an N-node cluster (default 3) where each node runs iris + kumod + a
Valkey member and Postgres lives on one node. Three guarantees: (1) mail keeps flowing when any
node — including the Postgres node — dies; (2) no observability event is lost during a Postgres
outage; (3) exactly one node applies configuration, chosen by a Postgres-independent, fenced,
quorum-based election. Technical approach from Phase 0 research: **Raft (openraft)** for
leadership + a tiny replicated metadata log; **ack-gated Valkey-Streams consumer groups** as the
durable event buffer with idempotent (upsert-keyed) persistence; **single Postgres + buffered-write
tolerance** (replicated HA left as an optional operator add-on). Single-node stays the default and
unchanged: cluster off ⇒ the node is its own permanent leader with direct writes and no peers.

## Technical Context

**Language/Version**: Rust (stable), async on Tokio — unchanged from the workspace.

**Primary Dependencies**: `openraft` (leader election + replicated log/state machine); a per-node
embedded durable store for the Raft log+state that does **not** depend on Postgres (e.g. `redb` or
`sled`); existing `redis` crate with the `cluster-async` feature (already enabled in `iris-redis`);
`axum` (reused for internal node-to-node Raft RPC); `sqlx`/existing repository layer; `tracing`.

**Storage**: PostgreSQL/TimescaleDB — **single instance + buffered-write tolerance** (durable
config + event hypertables, as today). Valkey **Cluster** — event bus + the durable event buffer
(and optionally a membership hint). Per-node **embedded store** — Raft log + snapshot + applied
metadata only (never secrets, never event data).

**Testing**: `cargo test` (unit: fencing/term logic, idempotent-upsert, config-apply guard;
integration: ack-gated ingest against real Valkey + Postgres, replay) + the **3-node Docker e2e
harness** in `tests/e2e-cluster/` (failover, buffer-and-sync, partition) — the Principle-III
Contract/E2E layer for this feature.

**Target Platform**: Linux servers, 3+ nodes behind a load balancer; local validation via Docker
Compose (3× iris+kumod+Valkey, 1× Postgres, 1× haproxy).

**Project Type**: Web service — Rust backend workspace + Vue 3 frontend (cluster-health page).

**Performance Goals**: leader failover well under 60 s (SC-004); buffered backlog fully drained
within minutes of Postgres recovery under nominal load (SC-003); tolerate loss of 1 of 3 nodes with
zero mail-flow downtime (SC-007); **zero added latency / zero behavior change on the single-node
path** (SC-006).

**Constraints**: single-node parity is non-negotiable (clustering strictly opt-in); the mail data
plane and event capture MUST NOT block on Postgres; at most one config applier at any instant
(fenced); secrets stay AES-GCM at rest and MUST NOT cross the inter-node channel in plaintext; RBAC
enforced server-side on every node.

**Scale/Scope**: default 3 nodes (odd quorum, tolerate 1 failure); buffer window target = survive a
node/OS restart (minutes–tens of minutes), bounded by Valkey memory, with alert + backpressure
beyond.

## Constitution Check

*GATE: evaluated before Phase 0 and re-checked after Phase 1 design. Result: **PASS** (no
unjustified violations).*

- **I. Functional Parity (NON-NEGOTIABLE)** — PASS. Clustering is additive and opt-in; single-node
  behavior is byte-for-byte preserved (FR-016/017/018, SC-006). The existing single-node suites are
  a required gate and must stay green with no config change.
- **II. Rust Safety & Idioms** — PASS. New `iris-cluster` crate uses typed errors (`DomainError`),
  no `unwrap` on fallible paths, immutability by default; leadership/term encoded as newtypes so a
  stale term is unrepresentable as "current".
- **III. Test-First (NON-NEGOTIABLE)** — PASS with note. Unit tests (fencing guard, idempotent
  upsert, config-apply epoch CAS) and integration tests (ack-gated replay) precede implementation;
  multi-node failover is covered by the e2e harness. Coverage ≥ 80%/crate, no regression.
- **IV. Clean REST API Boundary** — PASS. New operator-facing **read** endpoints (`/cluster/status`,
  `/cluster/buffer`) validated + documented in OpenAPI; internal Raft RPC is a separate internal
  contract, not the public REST surface.
- **V. Deterministic Policy Generation** — PASS. Policy generation is unchanged and still
  deterministic/previewable; this feature only *gates* apply behind leadership + a fencing token and
  stamps the applied-config epoch. Generation bytes are unaffected.
- **VI. Small, Focused Modules** — PASS. Coordination isolated in a new `iris-cluster` crate;
  ingest changes localized to `iris-workers`; apply-guard to `iris-api`/policy-apply path.
- **VII. Observability & Auditability** — PASS. Leadership changes, failovers, buffer backlog, and
  sync progress emit structured logs + metrics; config apply stays audited; a cluster-health view
  surfaces leader/quorum/backlog (US6).
- **VIII. Security by Default** — PASS with new requirement. RBAC + AES-GCM at rest unchanged;
  **inter-node Raft RPC must be authenticated and encrypted** (mTLS or a shared cluster secret) —
  carried as a research decision and a functional requirement, so no secret or event payload crosses
  the wire in the clear.

## Project Structure

### Documentation (this feature)

```text
specs/002-cluster-ha/
├── plan.md              # This file
├── research.md          # Phase 0 — the three deferred decisions, resolved
├── data-model.md        # Phase 1 — cluster entities + schema deltas
├── quickstart.md        # Phase 1 — run the 3-node harness + validate SC-001..008
├── contracts/
│   └── cluster-api.yaml # Phase 1 — operator-facing cluster read endpoints (OpenAPI)
└── tasks.md             # Phase 2 — created by /speckit-tasks (NOT here)
```

### Source Code (repository root)

```text
crates/
├── iris-cluster/         # NEW — Raft node (openraft), leadership + term/fencing, membership,
│                         #        embedded Raft store, internal RPC client/server glue
├── iris-redis/           # CHANGED (cluster support already landed) — ack-gating helpers on streams
├── iris-workers/         # CHANGED — ingest acks only after successful idempotent Postgres write;
│                         #           backlog/PEL metrics + backpressure
├── iris-api/             # CHANGED — /cluster/* read endpoints; config-apply guarded by
│                         #           leadership + epoch CAS; internal Raft RPC routes
├── iris-config/          # CHANGED — cluster settings (enable, node id, peers, bind, secret)
├── iris-db/              # CHANGED — migration: config_state.epoch (fencing), event unique ids
└── bin/iris/             # CHANGED — wire iris-cluster; single-node ⇒ permanent-leader shim

frontend/
└── src/pages/operations/ # CHANGED — Cluster Health page (leader, quorum, nodes, buffer backlog)

tests/
└── e2e-cluster/          # NEW — Docker harness + scenario tests (see PLAN.md)
```

**Structure Decision**: Web-app layout (existing Rust workspace + Vue frontend). Coordination is a
new focused crate `iris-cluster` (Principle VI); every other change is a localized delta to an
existing crate. The e2e harness lives in `tests/e2e-cluster/` and is the feature's Contract/E2E
layer.

## Complexity Tracking

| Violation / Addition | Why Needed | Simpler Alternative Rejected Because |
|----------------------|------------|--------------------------------------|
| New `openraft` dependency + a per-node embedded store | A Postgres-independent, fenced, quorum single-leader guarantee is a hard requirement (FR-008..012); Raft is the only option that delivers all of it plus a replicated log we can extend. | **PG advisory lock** ruled out by the spec (depends on the node that dies). **Valkey lease** rejected — correctness couples to cache-failover timing and gives weaker fencing (see research.md D1). |
| New `iris-cluster` crate | Keeps consensus/leadership/membership cohesive and testable, out of `iris-api`. | Folding it into `iris-api` would violate Principle VI (large, mixed-concern module) and tangle election with HTTP handlers. |
| Local embedded store (redb/sled) for Raft state | Raft state must survive restarts without Postgres or Valkey. | Storing Raft log in Postgres defeats PG-independence; in Valkey it couples consensus durability to the cache tier. |
