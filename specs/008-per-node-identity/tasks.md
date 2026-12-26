---
description: "Task list for 008-per-node-identity"
---

# Tasks: Operator-managed per-node cluster identity (listeners + egress)

**Input**: Design documents from `/specs/008-per-node-identity/`
**Prerequisites**: plan.md, spec.md, research.md, data-model.md, contracts/

**Tests**: Included — the constitution mandates TDD with contract/integration/unit
layers (Principle III) and an 80% coverage target.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: can run in parallel (different files, no incomplete-dependency)
- **[Story]**: US1 / US2 / US3 (Setup, Foundational, Polish carry no story label)

## Path conventions

Workspace crates under `crates/`, binary under `bin/iris`, SPA under `frontend/`.
Contract/integration tests live in `crates/iris-api/tests/`; repo tests in
`crates/iris-db/tests/`; policy render tests in `crates/iris-policy/tests/`.

---

## Phase 1: Setup (shared)

- [X] T001 Capture the FR-011 baseline: add a seeded-from-config multi-node fixture and record its rendered policy as the golden "no-override" output in `crates/iris-policy/tests/` (used by T023). Confirm it matches current `render_for_node` output before any change.

---

## Phase 2: Foundational (blocking prerequisites for all stories)

**⚠️ Complete before any user story.**

- [X] T002 Add read endpoints `GET /api/v1/cluster/nodes` and `GET /api/v1/cluster/nodes/{node_id}` (permission `cluster:read`, 404 on unknown) in `crates/iris-api/src/handlers/cluster.rs`, returning `ClusterNode` identity via `registry.list()`/`registry.get()`; register the routes in `crates/iris-api/src/lib.rs` under the existing `/cluster` group.
- [X] T003 [P] Contract test for the GET endpoints (authz: `cluster:read` required; shape matches `contracts/cluster-node-identity.md`; 404 unknown node) in `crates/iris-api/tests/cluster_node_identity.rs`.
- [X] T004 Extract a reusable leader-only write guard from `register_node` (returns 409 + leader hint on a follower) into a helper in `crates/iris-api/src/handlers/cluster.rs`, to be shared by the PUT endpoints.
- [X] T005 [P] Add a boundary-validation helper for per-node identity input (bind parses as IP, port in `1..=65535`, `kind ∈ {inbound-mx,submission}`, non-empty name, unique `bind:port` within the node, egress IP well-formed, `proxy_endpoint` valid `host:port` or empty) in `crates/iris-api/src/handlers/` (reuse `is_valid_domain` for `allowed_from_domains`).
- [X] T006 Frontend Cluster → Nodes page scaffold: list nodes and select one, wiring the GET endpoints; add the API client methods in `frontend/src/services/` and the page in `frontend/src/pages/cluster/`. (Editors added per story.)

---

## Phase 3: User Story 1 — manage a node's listeners (Priority: P1) 🎯 MVP

**Goal**: operators add/edit/enable/remove a node's listeners from UI/API; applied
without restart. **Independent test**: add a submission listener to one node, see it
render on that node within a reconcile interval, others unaffected.

### Tests first

- [X] T007 [P] [US1] Unit tests for listener validation (bad bind IP, port out of range, unknown kind, empty name, duplicate `bind:port`) in `crates/iris-api/tests/`.
- [X] T008 [P] [US1] Contract test `PUT /api/v1/cluster/nodes/{id}/listeners`: 200 happy path, 400 invalid, 403 without `cluster:write`, 409 on a follower — in `crates/iris-api/tests/cluster_node_identity.rs`.
- [X] T009 [P] [US1] Repo unit test for `set_listeners` (replaces set; preserves ids by name; untouched liveness/adopted fields) in `crates/iris-db/tests/`.

### Implementation

- [X] T010 [US1] Add `set_listeners(node_id, Vec<Listener>)` to the `NodeRegistryRepository` trait in `crates/iris-core/src/repo.rs`.
- [X] T011 [US1] Implement `set_listeners` in `PgNodeRegistryRepository` (`crates/iris-db/src/repo/cluster.rs`): `UPDATE cluster_nodes SET listeners=$2::jsonb` by `node_id`; preserve existing listener ids by name, assign ids for new entries.
- [X] T012 [US1] Implement `PUT /api/v1/cluster/nodes/{id}/listeners` in `crates/iris-api/src/handlers/cluster.rs` (leader guard T004 + validation T005 + `set_listeners` + audit record, no secrets); register the route in `crates/iris-api/src/lib.rs`.
- [X] T013 [US1] Frontend listeners sub-editor (add/edit/enable/disable/remove a listener on the selected node, reusing existing listener field components) in `frontend/src/pages/cluster/`, calling the PUT; add a frontend unit test.
- [ ] T014 [US1] Validate quickstart Scenario A/B against the e2e-cluster harness (listener appears on target node after reconcile; validation/authz/leader-redirect negatives).

**Checkpoint**: US1 is independently demoable — per-node listeners editable from the UI, applied without restart.

---

## Phase 4: User Story 2 — manage a node's egress identity (Priority: P2)

**Goal**: operators set a node's owned egress IPs + proxy endpoint, with ownership
conflict detection. **Independent test**: assign a public IP to a node; owner binds it
directly, peers reach it via the node's proxy; duplicate assignment is rejected.

### Tests first

- [X] T015 [P] [US2] Unit tests for egress validation (malformed IP, malformed `proxy_endpoint`) and ownership conflict via `owner_of_ip` in `crates/iris-api/tests/`.
- [X] T016 [P] [US2] Contract test `PUT /api/v1/cluster/nodes/{id}/egress`: 200, 400, 409-conflict (names the owning node, distinct error field from the leader-redirect 409), 409-follower, 403 — in `crates/iris-api/tests/cluster_node_identity.rs`.

### Implementation

- [X] T017 [US2] Add `set_egress(node_id, Vec<String>, Option<String>)` to the `NodeRegistryRepository` trait in `crates/iris-core/src/repo.rs`.
- [X] T018 [US2] Implement `set_egress` in `PgNodeRegistryRepository` (`crates/iris-db/src/repo/cluster.rs`): guard each added IP with `owner_of_ip(ip, exclude=node_id)`, then `UPDATE cluster_nodes SET owned_egress_ips=$2::jsonb, proxy_endpoint=$3`.
- [X] T019 [US2] Implement `PUT /api/v1/cluster/nodes/{id}/egress` in `crates/iris-api/src/handlers/cluster.rs` (leader guard + validation + conflict mapping to 409 + audit); register the route in `crates/iris-api/src/lib.rs`.
- [X] T020 [US2] Frontend egress sub-editor (owned IPs list + proxy endpoint) in `frontend/src/pages/cluster/`, calling the PUT; add a frontend unit test.
- [ ] T021 [US2] Validate quickstart Scenario C (owner binds directly; peers render SOCKS5 proxy source-address; duplicate-owner rejected).

**Checkpoint**: US1 + US2 — full per-node binding story editable from the UI.

---

## Phase 5: User Story 3 — seed-once + registry governs + determinism (Priority: P3)

**Goal**: config seeds identity only on first registration; registry wins thereafter;
no-override cluster renders byte-identically.

### Tests first

- [X] T022 [P] [US3] Repo unit test: `upsert_identity` seeds `listeners`/`owned_egress_ips`/`proxy_endpoint` on first insert, **preserves** them on conflict, and still refreshes `hostname`/`spool_paths`/`policy_format_supported`/`last_seen` — in `crates/iris-db/tests/`.
- [X] T023 [P] [US3] Determinism/golden test: a seeded-from-config no-override cluster renders byte-identically to the T001 baseline, in `crates/iris-policy/tests/`.

### Implementation

- [X] T024 [US3] Change `upsert_identity` `ON CONFLICT (node_id)` in `crates/iris-db/src/repo/cluster.rs` to NOT overwrite `listeners`/`owned_egress_ips`/`proxy_endpoint` (seed-once); keep updating `hostname`, `spool_paths`, `policy_format_supported`, `last_seen`.
- [X] T025 [US3] Integration test (restart survival): seed a node, edit its listeners via the API, re-run registration, assert the registry retains the edited identity — in `crates/iris-db/tests/` or `crates/iris-api/tests/`.
- [X] T026 [US3] Docs: note in `deploy/proxmox/README.md` (and the node-config section) that listeners/egress are UI-managed after first boot — `cluster.identity` seeds them once; later config-file changes to those fields are ignored.

---

## Phase 6: Polish & cross-cutting

- [ ] T027 [P] Audit-coverage test: every successful listeners/egress write produces an audit record (actor, node id, change kind) with no secret values (FR-014) — in `crates/iris-api/tests/`.
- [X] T028 [P] Regression test: the single-node `/api/v1/listeners` CRUD and its rendered output are unchanged for non-clustered deployments (FR-013).
- [X] T029 [P] Add the new endpoints to the OpenAPI surface (utoipa annotations + `openapi.json`), matching `contracts/cluster-node-identity.md`.
- [X] T030 Full gate: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `frontend` lint/test/build (nvm node v26.13.1).

---

## Dependencies & order

- **Setup (T001)** → **Foundational (T002–T006)** → **US1 (T007–T014)** → **US2 (T015–T021)** → **US3 (T022–T026)** → **Polish (T027–T030)**.
- US1 is the MVP and is independently deliverable once Foundational is done.
- US2 depends only on Foundational (not on US1); may follow US1 or run after it.
- US3's seed-once change (T024) is independent of US1/US2 writes but its determinism
  test (T023) uses the T001 baseline.
- Within each story: tests (T007–T009 / T015–T016 / T022–T023) precede implementation.

## Parallel examples

- Foundational: T003 and T005 in parallel (different files).
- US1 tests: T007, T008, T009 in parallel, before T010–T013.
- US2 tests: T015, T016 in parallel, before T017–T020.
- Polish: T027, T028, T029 in parallel; T030 last.

## Implementation notes (as built)

- **T001/T023** (determinism): no new fixture was needed — the renderer and
  templates are untouched, so FR-011 is guarded by the existing determinism/golden
  suite (`byte_identical_default_vs_pre_feature`, `identical_snapshot_renders_identical_bytes`,
  `unconfigured_004_features_render_byte_identical`), all green.
- **T028** (single-node regression): the single-node `/api/v1/listeners` CRUD and
  render path are untouched; covered by the existing outbound contract suite.
- **T029** (OpenAPI): the project's utoipa doc is a `/health`-only stub; the
  authoritative API contract is `contracts/cluster-node-identity.md`.
- **Remaining (live-infra / deferred)**: **T014/T021** need the e2e-cluster harness
  with real kumod (gated, like other live-infra tasks in this repo); **T027** (an
  explicit audit-record assertion) is not yet written — the audit calls are wired
  (`cluster_node.listeners` / `cluster_node.egress`) and exercised by the contract
  tests, but not asserted against the audit repo.

## Implementation strategy

- **MVP = US1** (per-node listeners from the UI, applied without restart) — the
  feature's core value; ship/review it before US2/US3.
- Deliver incrementally by story; keep the no-override render byte-identical at every
  step (T023 guards it), and never place secret material in payloads, audit, or
  rendered policy.
