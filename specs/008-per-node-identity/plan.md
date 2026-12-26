# Implementation Plan: Operator-managed per-node cluster identity (listeners + egress)

**Branch**: `008-per-node-identity` | **Date**: 2026-12-26 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `/specs/008-per-node-identity/spec.md`

## Summary

Expose each cluster node's listeners and egress identity (owned egress IPs +
proxy endpoint) for viewing and editing through the REST API and web UI, with the
`cluster_nodes` registry as the authoritative record. The registry, the
reconcile-driven render path, and the DB schema already support this: the reconcile
worker already builds a node's render identity from its own registry row each cycle
(`config_reconcile::node_identity` → `render_for_node`), and `cluster_nodes` already
persists `listeners`, `owned_egress_ips`, and `proxy_endpoint`. The feature is
therefore mostly an operator CRUD surface over the existing registry plus one
semantic change — node (re)registration must **seed identity once** instead of
overwriting it on every restart, so operator edits survive restarts.

## Technical Context

**Language/Version**: Rust (workspace, edition 2021); Vue 3 + TypeScript frontend.

**Primary Dependencies**: axum (REST), sqlx (Postgres), existing `iris-core`
entities/repos, `iris-policy` renderer, `iris-workers` reconcile, openraft-backed
leadership. No new crates expected.

**Storage**: PostgreSQL `cluster_nodes` table (migration 0012) — already has
`listeners jsonb`, `owned_egress_ips jsonb`, `proxy_endpoint text`, plus
`hostname`/`spool_paths` (out of scope to edit). No schema change anticipated.

**Testing**: `cargo test` (unit + contract + integration via iris-testkit against
Postgres/Redis); frontend unit tests; existing golden/determinism render tests.

**Target Platform**: Linux server (control plane).

**Project Type**: Web service + SPA (workspace of crates + `bin/iris`, `frontend/`).

**Performance Goals**: Operator edit visible on the target node within one reconcile
interval (~5s). No change to steady-state render cost.

**Constraints**: No-override cluster output byte-identical to today (determinism /
golden); secrets never in rendered policy/audit/snapshot (TLS keys stay path-only);
RBAC enforced server-side; leader-only writes (consistent with config apply).

**Scale/Scope**: Small clusters (single digits of nodes); a handful of new endpoints
+ one registry-semantics change + one frontend editor page.

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

- **I. Functional Parity First** — Additive; no existing capability removed. The
  single-node listener management path is untouched (FR-013). PASS.
- **II. Rust Idioms & Safety** — Reuses existing entities/repos/validators; no
  `unsafe`; validation returns typed errors. PASS.
- **III. Test-First (TDD) + layers** — Contract tests for new endpoints, unit tests
  for validation + seed-once semantics, a determinism/golden assertion for the
  no-override path, frontend tests for the editor. Tests precede implementation. PASS.
- **IV. Clean REST API** — New routes under the existing `/api/v1/cluster` group,
  resource-shaped (`/cluster/nodes[/:id]/…`), consistent envelope + RBAC. PASS.
- **V. Robust, lint-gated policy generation** — No change to the renderer or template;
  the lint gate and golden tests continue to guard output. PASS.
- **VI. Small focused modules** — New handler functions in the existing cluster
  handler module; registry methods added to the existing repo; a focused frontend
  page/component. PASS.
- **VII. Observability / determinism / auditability** — Every identity change is
  audited (FR-014); no-override render stays deterministic (FR-011). PASS.
- **VIII. Security** — Server-side RBAC (`cluster:read`/`cluster:write`), boundary
  validation, egress-ownership conflict detection, no secret material in control
  plane (FR-008/009/010/012). PASS.

No violations → Complexity Tracking left empty.

## Project Structure

### Documentation (this feature)

```text
specs/008-per-node-identity/
├── plan.md              # This file
├── research.md          # Phase 0 output
├── data-model.md        # Phase 1 output
├── quickstart.md        # Phase 1 output
├── contracts/           # Phase 1 output (REST contract for the new endpoints)
└── tasks.md             # Phase 2 output (/speckit-tasks — not created here)
```

### Source Code (repository root)

```text
crates/iris-core/
├── src/repo.rs              # NodeRegistryRepository: add operator write methods
│                            #   (set_listeners / set_egress) alongside upsert_identity
└── src/entity.rs            # Listener / NodeRegistration / ClusterNode (reuse; no new types expected)

crates/iris-db/
├── src/repo/cluster.rs      # PgNodeRegistryRepository: seed-once ON CONFLICT for identity;
│                            #   implement the new operator write methods + egress-conflict guard
└── migrations/              # No new migration expected (0012 already has the columns)

crates/iris-api/
└── src/handlers/cluster.rs  # New GET (list/one) identity + PUT listeners/egress handlers;
│                            #   leader-only writes (reuse register_node's 409-with-leader-hint)
└── src/lib.rs               # Register the new routes under /api/v1/cluster

crates/iris-workers/
└── src/config_reconcile.rs  # No change expected (already renders from the registry row)

frontend/
├── src/pages/cluster/       # Per-node identity editor (list nodes → edit listeners + egress)
└── src/services/            # API client additions for the new endpoints

tests/
├── contract (crates/iris-api/tests)  # new endpoints: authz, validation, leader-only, conflict
├── unit (iris-core/iris-db)          # seed-once semantics, validation, egress conflict
└── determinism/golden                # no-override cluster renders byte-identically
```

**Structure Decision**: Web-service + SPA workspace (Option 2 shape). The feature
threads through existing crates rather than adding new ones: registry repo
(`iris-core` trait + `iris-db` impl), REST surface (`iris-api`), and a frontend
editor (`frontend/`). The reconcile worker and policy renderer are unchanged.

## Complexity Tracking

> No constitution violations; nothing to justify.
