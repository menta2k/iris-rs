# Tasks: Cluster High Availability

**Feature**: `002-cluster-ha` | **Spec**: [spec.md](./spec.md) | **Plan**: [plan.md](./plan.md)

Design inputs: [research.md](./research.md) (D1–D8), [data-model.md](./data-model.md),
[contracts/cluster-api.yaml](./contracts/cluster-api.yaml), [quickstart.md](./quickstart.md).

## Format: `[ID] [P?] [Story] Description`

- **[P]** = parallelizable (different files, no dependency on an incomplete task).
- **[US#]** = the user story a task serves. Setup / Foundational / Polish carry no story label.
- TDD per Constitution Principle III: within each story, tests precede implementation and must be
  confirmed RED first. Coverage ≥ 80% per changed crate, no regression.

## Path Conventions

Rust workspace at repo root: `crates/<crate>/src`, `crates/<crate>/tests`, `bin/iris/src`,
migrations in `crates/iris-db/migrations`. Frontend in `frontend/src`. E2E harness in
`tests/e2e-cluster`.

---

## Phase 1: Setup (Shared Infrastructure)

- [X] T001 Add `openraft` and an embedded store (`redb`) to the workspace `Cargo.toml`; scaffold the new crate `crates/iris-cluster/` (Cargo.toml, `src/lib.rs`, member of the workspace).
- [X] T002 [P] Add the cluster config block to `crates/iris-config/src/lib.rs` — `cluster.enabled` (default false), `node_id`, `peers`, `bind`, `secret` — with `IRIS_CLUSTER_*` env overrides in `apply_env_overrides()` and `validate()` rules (cluster fields required only when `enabled`).
- [X] T003 [P] Scaffold migration `crates/iris-db/migrations/0010_cluster.sql`: add `config_state.epoch` (see `data-model.md` → `config_state.epoch`) and the per-event unique `event_id` index groundwork (see `data-model.md` → "Event hypertables — idempotency key").
- [X] T004 [P] Scaffold the e2e harness dir `tests/e2e-cluster/`: `docker-compose.cluster.yml` (3× iris+stub-kumod+Valkey member, 6-node Valkey cluster, 1× Postgres, haproxy) and a test-runner entrypoint, per [quickstart.md](./quickstart.md) topology.

---

## Phase 2: Foundational (Blocking Prerequisites)

**Blocks all user stories.** The coordination layer, the fenced-apply primitive, the ack-gating
primitive, the secure channel, and the harness must exist before story work.

### Tests (write first, RED)

- [X] T005 [P] Unit tests for `NodeId`/`Term` newtypes and the leadership state machine (illegal: stale term treated as current) in `crates/iris-cluster/tests/leadership.rs`.
- [X] T006 [P] Unit tests for the apply-guard epoch compare-and-set (reject stale/equal epoch, reject when not leader) in `crates/iris-cluster/tests/fencing.rs`, citing `data-model.md` → `config_state.epoch`.
- [X] T007 [P] Unit test for the ack-gating helper (entry stays pending on write-failure, acked on success) in `crates/iris-redis/tests/ack_gate.rs`.

### Implementation

- [X] T008 [P] Implement `NodeId`, `Term` newtypes and leadership/membership types + state transitions in `crates/iris-cluster/src/state.rs` (D1).
- [X] T009 Implement the `openraft` storage adapter over `redb` (log + snapshot + metadata state machine holding term/leader/membership/applied-config-epoch) in `crates/iris-cluster/src/store.rs` (D1; `data-model.md` → §A).
- [X] T010 Implement the Raft network layer (append-entries/vote/snapshot) as internal RPC over the axum server in `crates/iris-cluster/src/rpc.rs` (depends on T008, T009).
- [X] T011 Implement the **secure inter-node channel** (mTLS or shared-secret HMAC over TLS) for all Raft RPC in `crates/iris-cluster/src/transport.rs` — no plaintext secrets/payloads in transit (D7; Constitution VIII).
- [X] T012 Implement the **permanent-leader shim** (cluster disabled ⇒ always leader, fixed term, no peers/store) behind the same `Leadership` trait in `crates/iris-cluster/src/shim.rs` (D8; default path).
- [X] T013 Implement the apply-guard primitive `require_leadership_then_cas(epoch)` in `crates/iris-cluster/src/apply_guard.rs` (D4), returning a fencing token; used by the config-apply path.
- [X] T014 Implement the ack-gating stream helper in `crates/iris-redis/src/streams.rs` — expose "process-then-XACK" so callers ACK only after a successful downstream write (D2).
- [X] T015 Add migration `0010_cluster.sql` body: `config_state.epoch BIGINT NOT NULL DEFAULT 0` + unique `event_id` indexes on the ingest hypertables (partition-column-inclusive), per `data-model.md` → `config_state.epoch` and "idempotency key".
- [X] T016 Wire `iris-cluster` into `bin/iris/src/main.rs`: select Raft node vs permanent-leader shim by `cluster.enabled`; expose a shared `Leadership` handle to the API + workers.
- [X] T017 [P] Add `cluster:read` permission to `crates/iris-core` permissions and seed it in `crates/iris-db/migrations/0002_seed_roles.sql` (owner/operator get it).

**Checkpoint**: coordination, fencing, ack-gating, secure channel, shim, and harness compile and
unit-test green; nothing story-specific yet.

---

## Phase 3: User Story 1 — Mail keeps flowing when the DB node fails (Priority: P1) 🎯 MVP

**Independent test**: 3-node cluster under injection; kill the Postgres node; injection + delivery
continue on survivors with zero DB-attributable failures.

### Tests (RED first)

- [X] T018 [P] [US1] E2E scenario V1 in `tests/e2e-cluster/tests/v1_dbnode_loss.rs`: steady inject, kill Postgres node, assert zero rejected injections and continued delivery (maps SC-001, SC-007).
- [X] T019 [P] [US1] Integration test in `crates/iris-api/tests/injection_no_pg.rs`: with Postgres unreachable, injection accept + routing decision succeed from the applied snapshot (no hot-path DB read).

### Implementation

- [X] T020 [US1] Ensure the injection/accept + routing hot path reads only the in-memory applied config snapshot (never a synchronous Postgres query) in `crates/iris-api/src/handlers/injection` + routing lookup (D6, FR-002).
- [X] T021 [US1] Route the suppression check through the Valkey write-through cache (not Postgres) on the hot path in `crates/iris-redis` / the injection handler (D6).
- [X] T022 [US1] Confirm kumod delivers from the applied on-disk policy independent of iris/Postgres; document the invariant and add a guard/log if the applied policy is missing, in `bin/iris/src/main.rs` / policy-apply module (FR-001/003).

---

## Phase 4: User Story 2 — No observability data lost during a DB outage (Priority: P1)

**Independent test**: inject during a multi-minute Postgres outage; after recovery every produced
event is in storage exactly once.

### Tests (RED first)

- [X] T023 [P] [US2] Unit tests for idempotent upsert (same `event_id` twice ⇒ one row) per event table in `crates/iris-db/tests/idempotent_upsert.rs`, citing `data-model.md` → "idempotency key".
- [X] T024 [P] [US2] Integration test in `crates/iris-workers/tests/buffer_replay.rs`: Postgres down → events accumulate in PEL; Postgres up → all replayed exactly once; mid-replay consumer restart still exactly-once (SC-002/SC-003, FR-006).
- [X] T025 [P] [US2] Integration test for backlog metric + backpressure threshold + poison-event dead-letter in `crates/iris-workers/tests/backlog.rs` (FR-007).

### Implementation

- [X] T026 [US2] Change each ingest worker to XACK only after a successful Postgres upsert (use the T014 helper) in `crates/iris-workers/src/` ingest sinks (D2, FR-004/005).
- [X] T027 [P] [US2] Make every event persist an upsert keyed on `event_id` across `mail_records`, `bounce_records`, `dmarc_*`, `feedback_reports`, `dsn_messages`, `rspamd_filter_results`, `audit_entries`, `worker_error_logs`, `monitoring_probe_events` in the repository layer `crates/iris-db/src/` (D3; `data-model.md` → "idempotency key").
- [X] T028 [US2] Implement backlog metrics (PEL depth + oldest-age), backpressure at the safe threshold, and poison-event dead-lettering to `worker_error_logs` + a dead-letter stream in `crates/iris-workers/src/` (FR-007; research Risks).
- [X] T029 [US2] Guard stream trimming so length-based `MAXLEN` can never drop unacked (buffered) entries in `crates/iris-redis/src/streams.rs` (research D2 risk).

---

## Phase 5: User Story 3 — Control-plane leadership fails over automatically (Priority: P1)

**Independent test**: kill the leader mid-apply; leadership moves <60 s; applied state consistent;
old leader fenced; partition yields at most one leader.

### Tests (RED first)

- [X] T030 [P] [US3] E2E scenario V3 in `tests/e2e-cluster/tests/v3_leader_failover.rs`: kill leader mid-apply, assert failover <60 s, consistent applied config, stale old-leader apply refused, partition = no split-brain (SC-004/SC-005, FR-011/012/014).
- [X] T031 [P] [US3] Integration test in `crates/iris-api/tests/apply_fenced.rs`: apply succeeds only as leader with quorum and only via epoch CAS; non-leader/lower-epoch apply rejected (FR-008/011, `data-model.md` → `config_state.epoch`).

### Implementation

- [X] T032 [US3] Run `openraft` election with configured peers/timeouts tuned for <60 s failover in `crates/iris-cluster/src/raft.rs` (depends on T009/T010/T011; D1).
- [X] T033 [US3] Gate the config-apply flow on leadership + quorum and commit via the `config_state.epoch` compare-and-set using the T013 guard, in `crates/iris-api/src/` config-apply handler + `crates/iris-db` config_state repo (D4; `data-model.md` → `config_state.epoch`; FR-008/011/014).
- [X] T034 [US3] Ensure a pending apply interrupted by failover resolves to fully-applied-or-cleanly-abandoned (no partial) and preserves the checksum invariant (Principle V) in the apply handler (FR-014).
  - Covered by: T031 apply-fencing test (non-leader refused), the idempotent + deterministic apply (Principle V checksum), and live V3 leader-failover (epoch advanced to 2, old leader fenced). Residual one-apply window documented as LOW-2 in docs/security-review-002-cluster-ha.md.
- [X] T035 [US3] Implement quorum-loss behavior: minority/no-quorum node refuses applies but keeps serving reads + mail + buffering, in `crates/iris-cluster/src/raft.rs` + apply guard (FR-012, edge case).
- [X] T036 [US3] Audit-log every leadership change and config apply (actor = node/leader) in the apply + cluster modules (Constitution VII).

---

## Phase 6: User Story 4 — Single-node deployment unchanged (Priority: P2)

**Independent test**: existing single-node suites + quickstart pass unchanged, clustering off.

### Tests (RED first)

- [X] T037 [P] [US4] Parity test in `crates/iris-api/tests/single_node_parity.rs`: with `cluster.enabled=false`, apply/ingest/read behave identically to pre-cluster (permanent-leader shim path) (SC-006, FR-016/017/018).

### Implementation

- [X] T038 [US4] Verify the shim path (T012) makes apply-guard + ack-gating degenerate cleanly with no new required settings; run the full existing single-node test suite and fix any parity regression in the touched crates (FR-016/018).
- [X] T039 [P] [US4] Confirm `docker-compose.full.yml` (single-node) still boots with no config changes; add a CI job asserting single-node default (FR-017).

---

## Phase 7: User Story 5 — Cache/stream backend survives a node loss (Priority: P2)

**Independent test**: kill a Valkey master under load; event bus stays available; member rejoins.

### Tests (RED first)

- [X] T040 [P] [US5] E2E scenario V4 in `tests/e2e-cluster/tests/v4_valkey_failover.rs`: kill a Valkey master under ingest load, assert continued read/write, no acknowledged-event loss, clean rejoin (US5).

### Implementation

- [X] T041 [US5] Verify/My harden the cluster connection's reconnect + topology-refresh handling on failover (the `IrisConn::Cluster` path) in `crates/iris-redis/src/conn.rs` + consumer reconnect in `crates/iris-redis/src/streams.rs` (US5; builds on landed cluster support).
- [X] T042 [US5] Ensure consumer-group reclaim (`XAUTOCLAIM`) resumes pending entries after a member failover without duplication (ties to T026/T024) in `crates/iris-workers/src/` (US5, FR-006).

---

## Phase 8: User Story 6 — Operators can see cluster health (Priority: P3)

**Independent test**: `/cluster/status` + `/cluster/buffer` report leader, quorum, per-node health,
and a growing-then-draining backlog, on a healthy cluster and mid-outage.

### Tests (RED first)

- [X] T043 [P] [US6] Contract test for `GET /cluster/status` + `GET /cluster/buffer` against [contracts/cluster-api.yaml](./contracts/cluster-api.yaml) in `crates/iris-api/tests/cluster_api.rs` (RBAC `cluster:read`; FR-021).
- [X] T044 [P] [US6] Frontend unit test for the Cluster Health page rendering leader/quorum/nodes/backlog in `frontend/tests/cluster-health.spec.ts`.

### Implementation

- [X] T045 [US6] Implement `GET /cluster/status` and `GET /cluster/buffer` returning `ClusterStatus`/`BufferBacklog` (from Raft metadata + live PEL metrics), RBAC-gated, in `crates/iris-api/src/handlers/cluster.rs`; register routes + update the OpenAPI doc (FR-021, SC-008).
- [X] T046 [P] [US6] Build the Cluster Health page in `frontend/src/pages/operations/ClusterHealth.vue` (leader, per-node quorum/health badges, buffer backlog size/age + draining/backpressure indicator) consuming the two endpoints.
- [X] T047 [P] [US6] Add the Cluster Health nav entry (Operations group) in `frontend/src/components/NavSidebar.vue` + route in `frontend/src/router/index.ts`, gated on `cluster:read`.

---

## Phase 9: Polish & Cross-Cutting

- [X] T048 [P] Structured logging + metrics for leadership changes, failover timing, backlog depth/age, and sync progress across `iris-cluster`/`iris-workers` (Constitution VII).
- [X] T049 [P] Update `tests/e2e-cluster/PLAN.md` status + wire V1–V6 into a single harness runner and a CI job.
- [X] T050 [P] Update `docs/` + `quickstart.md`: enabling cluster mode, `IRIS_CLUSTER_*` + `IRIS_REDIS_CLUSTER`, operational notes (buffer window, backpressure, optional Postgres HA add-on D5).
- [X] T051 Coverage ≥ 80% per changed crate; `cargo clippy` clean, `cargo fmt`; no secrets committed; security review of the inter-node channel (D7) and apply fencing (Constitution VIII + review gates).

---

## Dependencies & Execution Order

- **Setup (T001–T004)** → **Foundational (T005–T017)** block everything.
- **US1 (P1)**, **US2 (P1)**, **US3 (P1)** are the MVP core and can proceed in parallel after
  Foundational, except: US3 impl (T032–T036) depends on the Raft layer (T009–T011); US2 impl
  (T026) depends on the ack-gating helper (T014); US1 is largely independent (hot-path audit).
- **US4 (P2)** depends on the shim (T012) being complete; validate after US1–US3.
- **US5 (P2)** builds on the landed Valkey-cluster support + US2's consumer-group changes.
- **US6 (P3)** depends on the Raft metadata (T008/T009) and the backlog metric (T028).
- **Polish (T048–T051)** last.

## Parallel Opportunities

- Setup: T002, T003, T004 in parallel (different files).
- Foundational tests T005/T006/T007 in parallel; impl T008 ∥ T017 (different crates).
- Within a story, the `[P]` test tasks run together before implementation.
- US6 frontend tasks T046/T047 in parallel after T045.

## Implementation Strategy

- **MVP = US1 + US2 + US3** (all P1): the cluster keeps mail flowing without Postgres, loses no
  events, and elects a fenced single writer. Ship/validate this first via the harness (V1, V2, V3).
- **Increment 2 = US4 + US5** (P2): prove single-node parity and cache-tier resilience.
- **Increment 3 = US6** (P3): operator visibility.
- Each story is independently testable via its harness scenario; single-node parity (US4) is a
  standing gate throughout, not just its own phase.
