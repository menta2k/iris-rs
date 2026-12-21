# Implementation Plan: iris-rs — KumoMTA Administration & Control Plane

**Branch**: `001-kumomta-control-plane` | **Date**: 2026-12-02 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `/specs/001-kumomta-control-plane/spec.md`

## Summary

iris-rs is a from-scratch Rust rewrite of the Go project `menta2k/iris`, an administration UI and control plane for KumoMTA, delivered with **exact functional parity** (constitution Principle I). Operators configure KumoMTA (listeners, egress, routing, deliverability, inbound, safety) through a web UI and a clean HTTP/JSON REST API; iris-rs compiles that desired state into a complete KumoMTA policy, applies it to `kumod` (reload vs restart detected automatically), and ingests KumoMTA's structured logs from a Redis event bus into TimescaleDB to power the Logs/Bounces/Feedback/DMARC/Dashboard views.

**Technical approach**: a Cargo workspace of many small domain crates behind a single `iris` binary; axum for the REST API with RBAC middleware and SSE; sqlx against PostgreSQL/TimescaleDB with embedded SQL migrations; a Redis client for Streams consumer groups, in-process command queues, and the write-through suppression cache; supervised Tokio tasks for the background workers; AES-GCM secret encryption; argon2 password hashing; TOTP MFA and signed stateless sessions. **Policy engine decision (resolved in research): Approach A — render Lua from a typed `ConfigSnapshot` via a template engine, gated by a Lua parse/lint check and deterministic ordering + checksums.** See [research.md](./research.md).

## Technical Context

**Language/Version**: Rust (stable, edition 2021; MSRV pinned in `rust-toolchain.toml`). Frontend: TypeScript 5 + Vue 3.

**Primary Dependencies**:
- Backend: `tokio`, `axum` + `tower`/`tower-http`, `sqlx` (Postgres), `redis` (aio + streams), `serde`/`serde_json`, `tracing`/`tracing-subscriber`, `thiserror`, `validator` (or `garde`) for boundary validation, `argon2`, `totp-rs`, session signing via `jsonwebtoken` or `rusty_paseto`, `aes-gcm`, `minijinja` (policy templating), `full_moon` and/or `mlua` (Lua lint gate), `instant-acme` + `rustls` (ACME), `async-imap` + a POP3 client (monitoring), `reqwest` (kumod HTTP, rspamd, webhook, Prometheus, LLM), `utoipa` (OpenAPI generation), `chrono`/`time`.
- Frontend: Vite, Vue 3, Vue Router, Pinia, an OpenAPI-generated TypeScript client, a component/UI kit (carried forward conceptually from the original Vuetify-based UI).

**Storage**: PostgreSQL/TimescaleDB — relational config tables + event hypertables + continuous aggregates; embedded versioned SQL migrations applied on startup when configured. Redis — event bus (Streams + consumer groups), in-process command queues, write-through suppression cache.

**Testing**: `cargo test` (unit + integration), `sqlx` test harness against a real Postgres/TimescaleDB (via docker compose or testcontainers), Redis-backed worker tests, contract tests driving the REST API, and frontend unit (Vitest) + e2e (Playwright). Coverage via `cargo llvm-cov` (≥80% gate).

**Target Platform**: Linux server (x86_64/arm64); containerized and as a Debian/RPM systemd package. Frontend is a static SPA served by the backend or a reverse proxy.

**Project Type**: Web application — backend Cargo workspace + `frontend/` SPA.

**Performance Goals**: Comfortably ingest KumoMTA log volume for a mid-size sender (target: sustain ≥ a few thousand log records/sec through the log-stream worker without backlog on commodity hardware); API p95 < 200 ms for typical config/list operations; policy render + lint of a realistic config < 500 ms.

**Constraints**: Deterministic policy output (byte-identical for identical snapshots); invalid policy never applied; secrets encrypted at rest and never logged/returned; RBAC enforced server-side; runs fully in stub mode with no live KumoMTA/rspamd.

**Scale/Scope**: Parity with ~132 original RPC operations across ~20 feature domains; ~50 UI pages; 13 background workers; dozens of config + event tables. Phased by the spec's user-story priorities (P1 spine first).

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

| Principle | Gate | Status |
|-----------|------|--------|
| I. Functional Parity First | Spec traces every original domain; omissions must be explicit & approved | PASS — spec FR-001…FR-051 cover all original nav/domains; no omissions declared |
| II. Rust Safety & Idioms | No `unsafe` w/o justification; immutability; typed boundaries; explicit errors | PASS (design) — workspace uses typed domain models, `thiserror`, repository traits; `unsafe` not anticipated |
| III. Test-First (NON-NEGOTIABLE) | Unit+integration+contract/e2e; ≥80% coverage; tests precede impl | PASS (plan) — tasks.md will order contract/integration tests before implementation; coverage gate in CI |
| IV. Clean REST API Boundary | Validated input, consistent errors, OpenAPI contract | PASS — `contracts/openapi.yaml`; `validator` at boundary; consistent envelope + `PERMISSION_DENIED` |
| V. Deterministic, Lint-Gated Policy Gen | Deterministic, validated, previewable, reload/restart-aware | PASS — Approach A w/ stable ordering, checksum (full + init-block), Lua lint gate, preview endpoint |
| VI. Small, Focused Modules | Many small crates by domain; files ≤800 LOC | PASS — ~14-crate workspace listed in Structure |
| VII. Observability & Auditability | Structured logging; audit of privileged actions; observable rendering | PASS — `tracing` everywhere; audit middleware; checksum/status/worker-error surfaces |
| VIII. Security by Default | Server-side RBAC; password+TOTP+signed sessions; secrets encrypted; startup secret validation | PASS — `iris-secrets` (AES-GCM), argon2, TOTP, signed sessions, RBAC middleware, fail-fast config |

**Result**: No violations. Complexity Tracking is empty (the multi-crate workspace is the *simpler* option under Principle VI, not an added complexity). Re-evaluated after Phase 1 design: still PASS — see note at end of Project Structure.

## Project Structure

### Documentation (this feature)

```text
specs/001-kumomta-control-plane/
├── plan.md              # This file
├── research.md          # Phase 0 output — decisions incl. policy-engine choice
├── data-model.md        # Phase 1 output — entities → tables/hypertables
├── quickstart.md        # Phase 1 output — local dev w/ stub mode + compose storage
├── contracts/
│   └── openapi.yaml     # Phase 1 output — REST API contract grouped by domain
├── checklists/
│   └── requirements.md  # Spec quality checklist (from /speckit-specify)
└── tasks.md             # Phase 2 output (/speckit-tasks — NOT created here)
```

### Source Code (repository root)

```text
Cargo.toml                     # workspace manifest
rust-toolchain.toml
crates/
├── iris-core/                 # domain types, Permission/Role, DomainError, ConfigSnapshot types
├── iris-config/               # process config (YAML + env overrides), global-settings resolution
├── iris-secrets/              # AES-GCM encryption of stored secrets; key loading + fail-fast
├── iris-db/                   # sqlx repositories (traits in core, impls here) + embedded migrations
├── iris-redis/                # Redis Streams consumer groups, command queues, suppression cache
├── iris-policy/               # KumoMTA policy renderer (typed snapshot → Lua via templates) + lint + checksum
├── iris-mta/                  # kumod adapter (HTTP/CLI) + in-memory stub; reload/restart hooks
├── iris-rspamd/               # rspamd client + stub
├── iris-acme/                 # ACME account/cert lifecycle, DNS-01 providers, HTTP-01 responder
├── iris-monitoring/           # IMAP/POP3 seed mailboxes, probe send/fetch/placement
├── iris-llm/                  # optional LLM client (subject + header analysis), graceful absence
├── iris-auth/                 # password (argon2), TOTP, signed sessions, bootstrap
├── iris-api/                  # axum REST handlers, RBAC middleware, OpenAPI (utoipa), SSE, validation
├── iris-workers/              # supervised Tokio tasks: the 13 stream consumers/schedulers
└── iris-testkit/              # shared test harness (Postgres/Redis fixtures, stub wiring, factories)
bin/
└── iris/                      # the binary: load config, run migrations, wire deps, serve API + workers
migrations/                    # (or crates/iris-db/migrations/) versioned SQL
frontend/
├── src/
│   ├── components/
│   ├── pages/                 # mirrors original nav: dashboard, outbound, operations, settings, …
│   ├── services/              # OpenAPI-generated client wrappers
│   ├── stores/                # Pinia
│   └── router/
└── tests/                     # Vitest (unit) + Playwright (e2e)
deploy/
├── compose/                   # dev storage (TimescaleDB + Redis) + full-stack compose
├── docker/                    # backend + frontend Dockerfiles
└── nfpm/                      # Debian/RPM packaging + systemd unit
```

**Structure Decision**: Web application (Option 2), specialized into a Cargo workspace of small domain crates (backend) plus a `frontend/` Vue SPA, matching constitution Principle VI. Repository traits live in `iris-core`; their sqlx/redis implementations live in `iris-db`/`iris-redis`, so business logic depends on abstractions and is unit-testable with fakes. The single `iris` binary wires everything and launches the supervised workers. **Post-Phase-1 re-check: PASS** — the design artifacts (research/data-model/contracts) introduced no new constitution conflicts; policy determinism, RBAC, secret handling, and TDD layering are all expressed in the contracts and data model.

## Complexity Tracking

> No constitution violations — this section is intentionally empty.
