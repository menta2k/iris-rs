# Implementation Plan: Runtime reliability

**Branch**: `009-runtime-reliability` | **Date**: 2026-12-26 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `/specs/009-runtime-reliability/spec.md`

## Summary

Make Postgres the single source of truth for suppressions and write them in the same transaction as the bounce. Treat Redis as a projection that repairs itself. Move connecting into the workers so the existing supervisor retries it, feed saved settings to the workers by polling, and publish per-node worker status. Details and rejected options are in [research.md](./research.md).

## Technical Context

**Language/Version**: Rust stable (edition 2021); Vue 3 + TypeScript.

**Primary Dependencies**: existing tokio, axum, sqlx, redis. No new crates.

**Storage**: PostgreSQL/TimescaleDB, migration `0023`; Redis/Valkey, single or cluster.

**Testing**: `cargo test` with real Postgres and Redis through `iris-testkit`; Vitest; `tests/e2e-cluster` for cluster-mode Redis.

**Target Platform**: Linux server.

**Project Type**: Web service + SPA (Cargo workspace, `bin/iris`, `frontend/`).

**Performance Goals**: log ingest throughput within 10% of today, measured before and after (T003, T039).

**Constraints**: default policy byte-identical; additive migration; safe with old and new nodes mixed; no secrets or message content in status or errors.

**Scale/Scope**: up to about 10 nodes and millions of suppressions, so sync works in batches of 500.

## Constitution Check

*GATE: passed before Phase 0, re-checked after Phase 1.*

- **I. Parity**: restores the original's automatic suppression and settings. The expiry change follows the documented setting and is announced. PASS.
- **II. Rust safety**: worker state is an enum; no `unsafe`; swallowed errors on cache writes and reclaim are removed. PASS.
- **III. Test-first**: every story starts with failing tests, including fault injection at each step. PASS.
- **IV. REST**: one new read endpoint, validation added to an existing one, OpenAPI updated. PASS.
- **V. Policy**: only the bounce domain can change output, and only when set. Golden test guards it. PASS.
- **VI. Small modules**: new files instead of growing `main.rs` (about 800 lines) and `deliverability.rs`. PASS.
- **VII. Observability**: central to the feature. PASS.
- **VIII. Security**: existing permissions; settings audited; error text bounded and scrubbed. PASS.

## Project Structure

### Documentation (this feature)

```text
specs/009-runtime-reliability/
├── spec.md  plan.md  research.md  data-model.md  quickstart.md  tasks.md
├── checklists/requirements.md
└── contracts/runtime.md
```

### Source Code (repository root)

```text
crates/iris-db/migrations/0023_runtime_reliability.sql
crates/iris-db/src/repo/
├── ingest.rs              # new: transactional bounce + suppression writes
├── suppression.rs         # new: moved from deliverability.rs, plus sync and import
└── worker_status.rs       # new
crates/iris-redis/src/
├── handle.rs              # new: connects on first use
└── streams.rs             # group start, lag
crates/iris-workers/src/
├── supervisor.rs          # new: moved from lib.rs, plus backoff and registry
├── settings.rs            # new: SettingsProvider
├── suppression_sync.rs    # new
├── log_stream.rs  dsn.rs  fbl.rs
crates/iris-api/src/handlers/workers.rs   # new
bin/iris/src/workers.rs                   # new: wiring moved out of main.rs
frontend/src/pages/operations/{WorkerErrors,Operations}.vue, pages/Dashboard.vue
```

**Structure Decision**: existing workspace layout. New files where a current one is near the 800-line limit.

## Rollout

Old nodes ignore the new tables. During a rolling upgrade an old node can still write a Redis-only suppression, so the import runs again once 24 hours after it first completes.

## Complexity Tracking

No violations.
