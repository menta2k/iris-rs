# Implementation Plan: Cluster-wide Configuration Propagation

**Branch**: `003-config-propagation` | **Date**: 2026-12-22 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `specs/003-config-propagation/spec.md`

## Summary

Make a configuration change applied on the cluster leader **converge on every node's kumod**, not just
the leader's. The rendered policy is node-parameterized — `rendered(node) = render(shared_desired_state
⊕ node_identity)` — so what propagates is the **shared desired-state snapshot** (stamped with a
monotonic epoch and a policy-format version), persisted to Postgres `config_state`; every node
(including the leader) runs a **reconcile loop** that adopts a newer epoch, materializes any required
secrets locally, renders its **own** policy from the snapshot combined with its **own** node identity,
and reloads/restarts — staggered across nodes. Apply becomes a **publish**: the leader renders +
lint-gates + epoch-CAS, then writes the snapshot to Postgres as a precondition gating any kumod
mutation; if Postgres is down the apply is refused with nothing touched. Node identity (listeners,
owned egress IPs, proxy endpoint) is **self-declared in each node's local config** and **registered to a
leader-owned Node table** that is part of the shared state so other nodes can render node-relative
egress. Secrets (DKIM keys) are generated once centrally, stored AES-GCM-encrypted, and materialized to
local key files per node — never crossing a node in the clear. Single-node mode stays the default and
behaves exactly as today.

Design basis: `docs/cluster-config-propagation-eval.md` (Option A2, Architecture X, three-plane model)
and `docs/cluster-egress-kumo-proxy.md` (node-relative egress).

## Technical Context

**Language/Version**: Rust (edition 2021, pinned via `rust-toolchain.toml`), async/tokio.

**Primary Dependencies**: axum (HTTP), sqlx (PostgreSQL/TimescaleDB), the `redis` crate for Valkey
(cluster-capable, incl. pub/sub), `openraft` (leadership/fencing, behind the off-by-default `raft`
feature), minijinja (policy templates), `aes-gcm` (secret encryption, existing `iris-secrets`).

**Storage**: PostgreSQL (`config_state` singleton — now carrying the shared snapshot + epoch + policy
format; new `cluster_nodes` registry; existing encrypted secrets) + Valkey (pub/sub "kick"; existing
streams/suppression). Per-node on-disk: rendered `policy.lua`, materialized DKIM key files, a small
local record of the last-adopted epoch.

**Testing**: `cargo test` (unit + contract + integration, per-crate), golden-render tests for the
node-parameterized policy, and the live `tests/e2e-cluster/` docker harness (new
`v5_config_propagation.sh`).

**Target Platform**: Linux servers; N-node cluster (default 3), each node runs iris + kumod + Valkey;
Postgres on one node.

**Project Type**: Rust workspace (~17 crates + `bin/iris`) with a Vue 3 + TS frontend (Cluster Health
page extended).

**Performance Goals**: cluster converges to an applied change within ~10 s (SC-001); a rejoining node
converges within ~30 s (SC-005); reconcile overhead negligible when idle (epoch comparison only).

**Constraints**: config changes refused while Postgres is offline (no partial apply); at most one node
restarting at a time on restart-class changes (SC-006); no plaintext secret material on any
cross-node path (SC-004); single-node parity byte-for-byte (SC-008).

**Scale/Scope**: small N (3–7 typical). Snapshot is small structured data (KB-scale). Node registry is
one row per node.

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

- **I. Functional Parity First** — ✅ Single-node behavior is unchanged (FR-028); the clustered path is
  additive and gated on cluster mode. No user-facing config capability is removed.
- **II. Rust Safety & Idioms** — ✅ No `unsafe`. Reconcile state and node identity modeled as typed
  values; the snapshot adopt/epoch logic uses `Result` + typed errors. Immutability: render produces new
  policy artifacts; the Node registry row is replaced, not mutated in place.
- **III. Test-First** — ✅ Contract tests (node-registration + cluster-status endpoints), integration
  tests (reconcile adopts newer epoch; refuses stale; PG-down refusal), golden render tests (per-node
  listeners + node-relative egress), and the e2e harness scenario precede implementation.
- **IV. Clean REST API Boundary** — ✅ New/extended endpoints (node registration, `/cluster/status` with
  per-node epoch) are typed JSON; RBAC enforced server-side on every node (FR-029).
- **V. Robust, Deterministic Policy Generation** — ✅ Core to this feature: render stays typed +
  lint-gated; the policy-format version (FR-026) protects determinism across node binary skew; the
  node-parameterized render is still a pure function of (snapshot, node identity). Reload-vs-restart
  detection (dual checksum) drives the rolling orchestration (FR-022).
- **VI. Small, Focused Modules** — ✅ New concerns land in focused modules: a reconcile worker, a node
  registry repo, a secret-materializer, a kick pub/sub client; the renderer gains a node-identity
  parameter rather than growing a new path.
- **VII. Observability & Auditability** — ✅ Apply/publish and each node's adopt are audited; per-node
  adopted epoch + checksum exposed in `/cluster/status` (FR-024); rollout halt on unhealthy restart is
  observable (FR-023).
- **VIII. Security by Default** — ✅ Secrets stay AES-GCM at rest and are materialized locally only
  (FR-017–021); never logged/returned/placed on a cross-node channel (FR-019); inter-node channel stays
  authenticated+encrypted (FR-030).

**Result: PASS.** No deviations requiring Complexity Tracking.

**Post-implementation re-check (T052) — still PASS.** All eight principles hold as built, verified by
the security review (`docs/security-review-003-config-propagation.md`, Principles V/VII/VIII) and the
green test suites (contract, integration, golden-render, parity). Two structural deviations from the
sketch below were made during implementation; neither is a constitution deviation:

1. **Reconcile worker lives in `iris-workers`, not `iris-cluster`.** The per-node reconcile loop
   (`ConfigReconciler`) needs `iris-policy` + `iris-mta` to render and install; placing it in the lean
   `iris-cluster` crate would have pulled those heavy deps into the single-node shim. The *pure* decision
   logic (`reconcile_decision`, `rollout::{classify,restart_gate}`, registry validation) stays in
   `iris-cluster`. This serves Principle VI (small, focused modules), not against it.
2. **`listeners` stays in `ConfigSnapshot`** rather than moving fully node-scoped: single-node renders
   listeners from the snapshot, and `render_for_node` overrides them per-node in cluster mode. This keeps
   the single-node path byte-identical (Principle I parity, FR-028).

Rolling-restart status (`restarting`) was added via a forward-only migration `0013_rollout_status.sql`
so `0012` stays checksum-stable under already-migrated databases.

## Project Structure

### Documentation (this feature)

```text
specs/003-config-propagation/
├── plan.md              # This file
├── research.md          # Phase 0 output
├── data-model.md        # Phase 1 output
├── quickstart.md        # Phase 1 output
├── contracts/           # Phase 1 output
│   ├── node-registration.md
│   └── cluster-status.md
├── checklists/
│   └── requirements.md  # (from /speckit-specify)
└── tasks.md             # Phase 2 output (/speckit-tasks)
```

### Source Code (repository root)

```text
crates/
├── iris-core/
│   └── src/
│       ├── snapshot.rs        # ConfigSnapshot gains epoch + policy_format; listeners move node-scoped
│       ├── entity.rs          # Node entity; Listener becomes node-scoped; Vmta egress-IP owner
│       └── repo.rs            # NodeRegistryRepository trait; ConfigSnapshotRepository (shared state)
├── iris-cluster/
│   └── src/
│       ├── reconcile.rs       # NEW: per-node reconcile loop (adopt newer epoch, render, install)
│       ├── registry.rs        # NEW: node-identity registration + conflict validation (leader)
│       ├── kick.rs            # NEW: Valkey pub/sub "kick" publisher/subscriber
│       └── rollout.rs         # NEW: staggered, health-checked rolling application
├── iris-policy/
│   └── src/
│       ├── apply.rs           # apply→publish; PG write gates kumod; node-param render entrypoint
│       ├── render.rs          # node-relative get_egress_source; node-scoped listeners
│       └── templates/policy.lua.jinja  # egress owner-relative; listeners from node identity
├── iris-secrets/
│   └── src/lib.rs             # materialize(secret)->local key file (0600) + DNS-safe accessors
├── iris-db/
│   ├── migrations/0012_config_propagation.sql  # snapshot+epoch+policy_format on config_state; cluster_nodes
│   └── src/repo/…             # PgNodeRegistryRepository; config_state snapshot get/set
├── iris-api/
│   └── src/handlers/cluster.rs   # node registration endpoint; /cluster/status per-node epoch
└── bin/iris/src/main.rs       # wire reconcile worker, kick, node self-registration at startup

frontend/
└── src/…                      # Cluster Health page: per-node adopted epoch, drift, rollout state

tests/
└── e2e-cluster/
    ├── docker-compose.cluster.yml   # add a real proxy-server + 2 egress IPs
    └── v5_config_propagation.sh     # NEW scenario (7 checks from spec §Validation)
```

**Structure Decision**: Extend the existing workspace crates in place — no new crate. Coordination
logic (reconcile, registry, kick, rollout) joins `iris-cluster`; rendering changes join `iris-policy`;
secret materialization joins `iris-secrets`; persistence joins `iris-db`/`iris-core`. This keeps the
single-node path untouched (all new behavior is cluster-gated) and respects Principle VI.

## Complexity Tracking

No constitution deviations. The one judgment call — each node renders locally (Architecture X) rather
than the leader rendering per-node blobs — is justified in research.md D2 and reduces complexity (node
facts stay node-local; no central per-node render registry), so it needs no complexity waiver.
