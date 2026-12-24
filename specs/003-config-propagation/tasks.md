---
description: "Task list for Cluster-wide Configuration Propagation (003)"
---

# Tasks: Cluster-wide Configuration Propagation

**Input**: Design documents from `specs/003-config-propagation/`

**Prerequisites**: plan.md, spec.md, research.md, data-model.md, contracts/

**Tests**: REQUIRED — Constitution III (Test-First) is NON-NEGOTIABLE. Contract/integration/golden tests
precede implementation and must fail first.

**Organization**: grouped by user story (US1–US6) so each is an independently testable increment. All
new behavior is **cluster-gated**; single-node mode stays exactly as today (FR-028, verified in Polish).

## Format: `[ID] [P?] [Story] Description`

- **[P]** = parallelizable (different files, no incomplete-dependency)
- Cluster coordination code lives in `crates/iris-cluster/`; rendering in `crates/iris-policy/`;
  persistence in `crates/iris-db/` + `crates/iris-core/`; secrets in `crates/iris-secrets/`; wiring in
  `bin/iris/`; harness in `tests/e2e-cluster/`.

---

## Phase 1: Setup

- [X] T001 Confirm `003-config-propagation` branch, cluster harness builds (`docker compose -f tests/e2e-cluster/docker-compose.cluster.yml build`), and `cargo build --workspace --features raft` is green as the baseline.
- [X] T002 [P] Add a feature-scoped tracing target/log fields for config propagation (`config.epoch`, `node_id`, `adopted_epoch`) in `crates/iris-cluster/src/lib.rs` for observability (Principle VII).

---

## Phase 2: Foundational (Blocking Prerequisites)

**⚠️ No user story work begins until this phase is complete.**

- [X] T003 Write migration `crates/iris-db/migrations/0012_config_propagation.sql`: add `snapshot jsonb NOT NULL DEFAULT '{}'` and `policy_format int NOT NULL DEFAULT 1 CHECK (policy_format >= 1)` to `config_state` (per data-model.md `config_state.snapshot`, `config_state.policy_format`; `config_state.epoch` already exists from 0010); create `cluster_nodes` table with all fields + constraints from data-model.md `cluster_nodes` (`status` enum, `owned_egress_ips` globally-unique IPs, `adopted_epoch >= 0 DEFAULT 0`, `policy_format_supported >= 1`).
- [X] T004 [P] Add migration test in `crates/iris-db/tests/migrations.rs`: assert `config_state.snapshot`/`policy_format` present, `cluster_nodes` exists with the status enum + egress-IP uniqueness constraint (data-model.md `cluster_nodes.owned_egress_ips`).
- [X] T005 Extend `ConfigSnapshot` in `crates/iris-core/src/snapshot.rs`: add `epoch: u64` + `policy_format: u32`; **remove `listeners`** from shared state (move to node identity); keep the `sorted()` determinism contract. (data-model.md "Changed: ConfigSnapshot")
- [X] T006 [P] Add `NodeIdentity` type in `crates/iris-core/src/snapshot.rs` (or `entity.rs`): `node_id`, `listeners`, `hostname`, `spool_paths`, `owned_egress_ips`, `egress_owner_map` (data-model.md "New: NodeIdentity").
- [X] T007 [P] Add the `Node` entity in `crates/iris-core/src/entity.rs` and make `Listener` node-scoped (carried in `NodeIdentity`/`cluster_nodes`, not the shared snapshot) (data-model.md "Changed: Listener and Vmta").
- [X] T008 Define repository traits in `crates/iris-core/src/repo.rs`: `NodeRegistryRepository` (upsert facts, get all, set adopted epoch/status, conflict check) and extend `ConfigStateRepository` to read/write `snapshot` + `epoch` + `policy_format` (data-model.md `config_state`, `cluster_nodes`).
- [X] T009 Implement `PgNodeRegistryRepository` and the extended `PgConfigStateRepository` in `crates/iris-db/src/repo/`: snapshot/epoch/policy_format get+set; node upsert with egress-IP global-uniqueness enforcement; adopted-epoch/status writes (data-model.md rules under `cluster_nodes`).
- [X] T010 [P] Unit tests in `crates/iris-db/tests/` for the registry repo: upsert, get-all, egress-IP conflict rejected, adopted-epoch monotonic write (data-model.md `cluster_nodes.owned_egress_ips`, `.adopted_epoch`).

**Checkpoint**: schema, entities, and persistence exist — user stories can begin.

---

## Phase 3: User Story 1 - A config change reaches every node (Priority: P1) 🎯 MVP

**Goal**: A change applied on the leader converges on every node's kumod via Postgres `config_state` +
a per-node reconcile loop + a Valkey kick.

**Independent Test**: Apply a routing/pool change on a healthy 3-node cluster; inject at each node →
all route the new way; `/cluster/status` shows every node at the new epoch.

### Tests (write first, must fail)

- [X] T011 [P] [US1] Contract test for apply-as-publish in `crates/iris-api/tests/contract/` per contracts/cluster-status.md: healthy leader apply advances `config_state.epoch` and publishes a kick; follower apply → 409 (no `config_state` change).
- [X] T012 [P] [US1] Integration test for the reconcile loop in `crates/iris-cluster/tests/`: new epoch published → node adopts E, renders, `adopted_epoch == E`; stale epoch (`E <= adopted_epoch`) → no-op (data-model.md `cluster_nodes.adopted_epoch`; FR-005).
- [X] T013 [P] [US1] Integration test: two rapid applies → every node ends at the latest epoch, none regresses (contracts/node-registration.md reconcile tests).

### Implementation

- [X] T014 [US1] Reorder `PolicyService::apply` in `crates/iris-policy/src/apply.rs` to apply-as-publish: render → lint-gate → epoch CAS → **write snapshot+epoch+policy_format to `config_state` (gates any kumod mutation)** → publish kick; in cluster mode the leader does NOT install to kumod inline (research D4; contracts/cluster-status.md).
- [X] T015 [US1] Add the Valkey "kick" publisher/subscriber in `crates/iris-cluster/src/kick.rs` (channel `iris.config.kick`, payload = new epoch); publish on publish, subscribe in the reconcile worker (FR-004).
- [X] T016 [US1] Implement the reconcile loop in `crates/iris-cluster/src/reconcile.rs` per contracts/node-registration.md "Reconcile": read `config_state`; skip if `E <= adopted_epoch`; render locally; install; write `adopted_epoch`/`adopted_checksum`/`status` (FR-003/005). Periodic-tick backstop + kick trigger (FR-004).
- [X] T017 [US1] Add `render(snapshot, node_identity)` entrypoint in `crates/iris-policy/src/render.rs` (node identity parameter; US2 fills egress/listener specifics) so the reconcile loop can render per node.
- [X] T018 [US1] Wire the reconcile worker + kick subscriber into `bin/iris/src/main.rs` (cluster mode only; single-node skips it — FR-028).
- [X] T019 [P] [US1] Extend `GET /cluster/status` in `crates/iris-api/src/handlers/cluster.rs` to report per-node `adopted_epoch`/`adopted_checksum` and derived `config_state` (in_sync/catching_up) (contracts/cluster-status.md; FR-024).

**Checkpoint**: MVP — a change propagates to all nodes and drift is visible.

---

## Phase 4: User Story 2 - Each node serves its own identity (Priority: P1)

**Goal**: Each node registers its self-declared identity and renders node-scoped listeners + node-relative
egress.

**Independent Test**: Same snapshot on all nodes → each binds its own address/hostname; message for an
IP owned by node B injected on node A egresses via B's proxy (B binds directly).

### Tests (write first, must fail)

- [X] T020 [P] [US2] Contract tests for `POST /cluster/nodes/register` in `crates/iris-api/tests/contract/` per contracts/node-registration.md: leader accepts + upserts facts; follower → 409; second node claiming an owned IP → 409 conflict; intent fields (pool/routing) ignored (FR-015/016; data-model.md `cluster_nodes.owned_egress_ips`).
- [X] T021 [P] [US2] Golden render tests in `crates/iris-policy/tests/`: `render(snapshot, node_identity)` for two identities → each emits its OWN listeners (bind/port/hostname) and node-relative egress (owned IP → `source_address`; else → owner's `socks5_proxy_server`) (research D2/D7; data-model.md NodeIdentity).

### Implementation

- [X] T022 [US2] Implement node-identity registration in `crates/iris-cluster/src/registry.rs`: leader-only validation, egress-IP global-uniqueness conflict → `status = conflict`, facts-only (reject intent) (FR-015/016; data-model.md `cluster_nodes`).
- [X] T023 [US2] Add `POST /api/v1/cluster/nodes/register` handler in `crates/iris-api/src/handlers/cluster.rs` (RBAC `cluster:write`, leader-forward 409) returning `target_epoch` + `policy_format` (contracts/node-registration.md).
- [X] T024 [US2] Node self-registration at startup in `bin/iris/src/main.rs`: read this node's identity from local config, propose to the leader, retry/backoff (research D5; FR-011/012).
- [X] T025 [US2] Node-scoped listeners in the renderer/template: `crates/iris-policy/src/render.rs` + `templates/policy.lua.jinja` emit listeners from `NodeIdentity`, not the shared snapshot (FR-013).
- [X] T026 [US2] Node-relative `get_egress_source` in `crates/iris-policy/src/render.rs` + `templates/policy.lua.jinja`: owned IP → `source_address`; else → `socks5_proxy_server` from the egress owner map; build the owner map from `cluster_nodes` (FR-014; research D7; supersedes global `v.proxy_server`).
- [X] T027 [P] [US2] Config plumbing in `crates/iris-config/src/lib.rs`: local node-identity config (binds, hostname, spool paths, owned egress IPs, proxy endpoint) + env overrides (FR-011).

**Checkpoint**: nodes are node-parameterized and cross-node egress works.

---

## Phase 5: User Story 3 - DKIM / secrets replicated to every signing node (Priority: P2)

**Goal**: Secret material generated once centrally, materialized to local key files per node, never on a
shared path.

**Independent Test**: Add a signer → each node materializes the key file and signs verifiably against one
DNS public key; private key never appears in log/cache/inter-node payload.

### Tests (write first, must fail)

- [X] T028 [P] [US3] Integration test in `crates/iris-cluster/tests/`: reconcile materializes the DKIM key file (`0600`) before activating the referencing policy; undecryptable/missing secret → adopt aborts, prior policy stays live (FR-018/021; data-model.md "Secret materialization record").
- [X] T029 [P] [US3] Test in `crates/iris-secrets/tests/`: `materialize` writes the decrypted key only to the local file and returns no plaintext through any logged/serialized path (FR-019).

### Implementation

- [X] T030 [US3] Add `materialize(secret) -> local key file (0600)` in `crates/iris-secrets/src/lib.rs`, decrypting from the encrypted store; never log/return plaintext (FR-017/018/019; Constitution VIII).
- [X] T031 [US3] Reconcile step in `crates/iris-cluster/src/reconcile.rs`: before render/install, materialize all secrets the adopted snapshot references; abort adopt on failure (FR-020/021).
- [X] T032 [US3] Ensure DKIM key generation is central+once (leader, at signer creation) and stored encrypted — verify/adjust the signer-create path in `crates/iris-api`/`iris-core` so nodes never generate keys (FR-017; research D6).
- [X] T033 [P] [US3] Two-step rotation ordering: publish provisions the new key everywhere before the snapshot referencing the new selector activates — assert via an integration test in `crates/iris-cluster/tests/` (FR-020).

**Checkpoint**: DKIM signing works cluster-wide with no key material on any shared substrate.

---

## Phase 6: User Story 4 - Config apply refused while Postgres is offline (Priority: P2)

**Goal**: Apply during a PG outage is cleanly refused, nothing touched; mail keeps flowing.

**Independent Test**: Stop Postgres; apply → 503 dependency error, no kumod touched anywhere, mail flows;
restore → apply succeeds and propagates.

### Tests (write first, must fail)

- [X] T034 [P] [US4] Integration test in `crates/iris-policy/tests/` (or `iris-api` contract): apply with the `config_state` write failing (PG down) → `503`, `config_state` unchanged, NO kumod write occurs (FR-006/007; contracts/cluster-status.md apply test 3).

### Implementation

- [X] T035 [US4] In `crates/iris-policy/src/apply.rs`, make the `config_state` write a hard precondition: surface a clear dependency error (503) when PG is unreachable and guarantee no kumod mutation and no partial state on any node (FR-006/007). (Builds on T014.)
- [X] T036 [P] [US4] Confirm mail-plane independence: add/extend an assertion that the data plane (on-disk policy delivery + event buffering) is untouched by a refused apply (FR-008) — reuse/extend the 002 buffering checks.

**Checkpoint**: the Postgres-as-source-of-truth boundary is enforced and safe.

---

## Phase 7: User Story 5 - Self-healing convergence & drift visibility (Priority: P3)

**Goal**: Rejoining/new nodes converge automatically and report catch-up state.

**Independent Test**: Kill a node, apply a change, bring it back → converges + materializes secrets with no
manual action; status shows catch-up then in-sync.

### Tests (write first, must fail)

- [X] T037 [P] [US5] Integration test in `crates/iris-cluster/tests/`: a node starting at an old `adopted_epoch` converges to the current epoch on the next reconcile and transitions `catching_up → active` (data-model.md state transitions; FR-025).
- [X] T038 [P] [US5] Test: a node whose `policy_format_supported < config_state.policy_format` does NOT render and reports "incompatible/catching up" (research D3; FR-026; data-model.md `cluster_nodes.policy_format_supported`).

### Implementation

- [X] T039 [US5] Status lifecycle in `crates/iris-cluster/src/reconcile.rs` + registry: set `catching_up` on join/new-epoch, `active` when `adopted_epoch == config_state.epoch` and secrets materialized; serve reads while catching up (FR-025; data-model.md "State transitions").
- [X] T040 [US5] Policy-format gate in `crates/iris-cluster/src/reconcile.rs` + `crates/iris-policy/src/render.rs`: refuse to render a snapshot whose `policy_format` exceeds this node's supported version (FR-026; research D3).
- [X] T041 [P] [US5] Surface `config_state` per-node derivation (in_sync/catching_up/incompatible/conflict) in `GET /cluster/status` (contracts/cluster-status.md; FR-024).

**Checkpoint**: membership changes and rolling upgrades are safe and observable.

---

## Phase 8: User Story 6 - Rolling application, no cluster-wide mail gap (Priority: P3)

**Goal**: Restart-class changes apply staggered + health-checked; reload-only changes don't restart.

**Independent Test**: Apply a listener change → nodes restart one at a time; at no instant are all nodes
down for intake; a failed restart halts the rollout.

### Tests (write first, must fail)

- [X] T042 [P] [US6] Integration test in `crates/iris-cluster/tests/`: an `init_checksum`-changing publish across nodes → at most one restarting at a time; an unhealthy node halts the rollout; reload-only publish applies without restart serialization (FR-022/023; research D8; contracts/node-registration.md rollout tests).

### Implementation

- [X] T043 [US6] Implement `crates/iris-cluster/src/rollout.rs`: detect restart-class (init_checksum changed) vs reload-only; serialize restarts (at most one node at a time), health-check between, halt on failure (FR-022/023; research D8).
- [X] T044 [US6] Integrate rollout gating into the reconcile install step in `crates/iris-cluster/src/reconcile.rs` (restart path waits its turn; reload path proceeds) (FR-022).
- [X] T045 [P] [US6] Add the `rollout` object (restarting node, halted) to `GET /cluster/status` (contracts/cluster-status.md; FR-023).

**Checkpoint**: disruptive changes never dip cluster-wide intake.

---

## Phase 9: Polish & Cross-Cutting

- [X] T046 [P] Frontend: extend the Vue Cluster Health page (`frontend/src/…`) with per-node adopted epoch/checksum, in-sync/catching-up/incompatible/conflict badges, owned egress IPs + hostname, and the rollout banner (contracts/cluster-status.md "Frontend").
- [X] T047 Add the live harness scenario `tests/e2e-cluster/v5_config_propagation.sh` covering all 7 checks (quickstart.md matrix) and extend `docker-compose.cluster.yml` with a real `proxy-server` + two egress IPs owned by different nodes.
- [X] T048 [P] **Parity guard**: add/confirm a single-node test proving apply still renders+records+installs inline with no reconcile/kick/registry/rollout observable (FR-028; SC-008).
- [X] T049 [P] Docs: update `docs/clustering.md` and cross-link `docs/cluster-config-propagation-eval.md` + `docs/cluster-egress-kumo-proxy.md`; note the apply-as-publish behavior change.
- [X] T050 [P] Security review (secrets never on the wire/log — FR-019; RBAC on new endpoints — FR-029; inter-node channel auth — FR-030) and run `security-reviewer`.
- [X] T051 Coverage check: ≥80% per touched crate, no regression (Constitution III); run `cargo test --workspace --features raft`, `cargo clippy --all-targets`, `cargo fmt --all --check`.
- [X] T052 Re-run the Constitution Check post-implementation and update `plan.md` if anything shifted.

---

## Dependencies & Execution Order

- **Setup (P1)** → **Foundational (P2)** blocks everything.
- **US1 (P3)** is the MVP and underpins US3–US6 (reconcile loop + apply-as-publish). US2 (P4) is the other
  P1 and is required for the render to be correct per node; US1 and US2 can proceed in parallel after
  Foundational, but the e2e scenario needs both.
- **US3/US4 (P2)** depend on US1's reconcile + publish. **US5/US6 (P3)** depend on US1 (+US2 for US5's
  identity, +reconcile install for US6).
- **Polish** last.

## Parallel opportunities

- Foundational: T004, T006, T007, T010 marked [P].
- Within a story, [P] tasks touch different files (tests vs handlers vs template). Tests across stories
  (T011/T012/T013, T020/T021, …) can be written in parallel up front (TDD).
- Polish T046/T048/T049/T050 are independent [P].

## MVP scope

**US1 alone** (plus Foundational) delivers the core value: a config change made on the leader converges
on every node. US2 makes that render correct in a real multi-node topology (listeners + cross-node
egress) and is the natural second increment to pair with US1 for the first demoable cluster.
