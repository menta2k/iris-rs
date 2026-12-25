# Implementation Plan: Allowed From Domains (Submission Guardrail)

**Branch**: `007-allowed-from-domains` | **Date**: 2026-12-24 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `/specs/007-allowed-from-domains/spec.md`

## Summary

Add an optional per-submission-listener set of authorized `From:` domains. iris stores the set on
the existing `Listener` config and renders it into the generated kumod Lua policy as a guard inside
the already-present `smtp_server_message_received` hook: for an **authenticated** session on a
submission listener whose set is **non-empty**, a message whose `From:` header domain is not in the
set is rejected `550 5.7.1`; otherwise the message proceeds unchanged. When no listener configures a
set, **no new Lua is emitted and the rendered policy is byte-identical to today** (constitution V).
The guardrail reuses proven building blocks already in the template — `msg:from_header().domain`
(used by VERP, template:262) and the `authz_id`/`authn_id` auth check (template:131,280) — so the
new logic is a small, typed addition spread across the existing listener config path, renderer, API,
and the declarative frontend listener schema.

## Technical Context

**Language/Version**: Rust (stable, edition 2021), Tokio async; Vue 3 + TypeScript frontend.

**Primary Dependencies**: axum (HTTP), sqlx + PostgreSQL (config storage), minijinja (policy
template render), existing `iris-policy` lint gate. No new crates.

**Storage**: PostgreSQL — `listeners` table; add one additive column (`text[]`). Config snapshot
(`config_state.listeners` jsonb) already carries listeners verbatim.

**Testing**: `cargo test` (unit + integration + contract), `cargo fmt`, `cargo clippy -D warnings`;
golden/determinism render tests (`crates/iris-policy/tests`); behavioral e2e vs real kumod
(`tests/e2e-behavior`); frontend Vitest.

**Target Platform**: Linux server (control plane) + kumod (enforces the rendered policy).

**Project Type**: Web application — Rust workspace backend + Vue frontend.

**Performance Goals**: No measurable change; the guard is an in-process table lookup per received
message on opted-in listeners only. No added network I/O.

**Constraints**: **Byte-identical default render** (FR-005/SC-003) is the hard gate — the entire
guard block + lookup table render only when at least one submission listener has a non-empty set.
Deterministic output (sorted set). No secrets involved (domains are not sensitive).

**Scale/Scope**: One entity field; one migration; one renderer block; one API field + validation;
one frontend field spec. ~8–10 touched files plus tests.

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

- **I. Functional Parity First** — PASS. Additive, operator-opt-in guardrail; preserves all existing
  behavior. No original capability removed; default path unchanged (byte-identical render).
- **II. Rust Safety & Idioms** — PASS. New state is an immutable `Vec<String>` field; validation is a
  pure, typed function returning `Result`; no `unsafe`, no `unwrap` on fallible paths.
- **III. Test-First (NON-NEGOTIABLE)** — PASS. Plan orders tests before code at all three layers:
  unit (domain-normalization/validation + the "any opted-in?" render gate), integration (repo column
  round-trip + render golden with and without a set, determinism), contract (listener API accepts and
  validates the field), e2e (behavioral: real kumod rejects a disallowed `From:` on an authenticated
  submission, accepts an allowed one, and never touches inbound/bounce). ≥80% coverage held.
- **IV. Clean REST API Boundary** — PASS. Reuses the existing listener endpoints; validates each
  domain at the boundary; updates the OpenAPI contract and the frontend client schema.
- **V. Robust, Deterministic Policy Generation** — PASS (central). Typed model → minijinja; sorted
  set for determinism; lint gate runs on the generated Lua; golden proves byte-identical default and
  a stable rendered guard; previewable/checksummed like all policy.
- **VI. Small, Focused Modules** — PASS. Changes ride existing files; the renderer block and a small
  validation helper stay well under size limits.
- **VII. Observability & Auditability** — PASS. Listener edits already audit (`listener.update`,
  outbound.rs); a guardrail rejection is a standard kumod reception refusal, observable in kumod logs
  like other `kumo.reject` paths.
- **VIII. Security by Default** — PASS. Enforcement is server-rendered policy run by kumod (not the
  UI); management reuses existing listener RBAC (`OutboundWrite`/`OutboundRead`); domains carry no
  secret material and never appear anywhere a secret would be forbidden.

**Result: PASS — no violations. Complexity Tracking not required.**

## Project Structure

### Documentation (this feature)

```text
specs/007-allowed-from-domains/
├── plan.md              # This file
├── research.md          # Phase 0 output
├── data-model.md        # Phase 1 output
├── quickstart.md        # Phase 1 output
├── contracts/           # Phase 1 output (listener API delta)
└── tasks.md             # Phase 2 output (/speckit-tasks)
```

### Source Code (repository root)

```text
crates/
├── iris-core/
│   └── src/entity.rs                      # Listener gains `allowed_from_domains: Vec<String>`
│   └── src/snapshot.rs                    # sort the set in ConfigSnapshot::sorted() (determinism)
├── iris-db/
│   ├── migrations/0015_listener_allowed_from.sql   # additive `ALTER TABLE listeners ADD COLUMN`
│   └── src/repo/outbound.rs               # NewListener field; INSERT/UPDATE/row mapping
├── iris-policy/
│   ├── src/templates/policy.lua.jinja     # guard block + per-listener lookup table (gated)
│   └── tests/{golden.rs,determinism.rs,node_render.rs}  # default byte-identical + rendered guard
└── iris-api/
    ├── src/handlers/outbound.rs           # ListenerBody field + domain validation + listener_json
    └── tests/contract/outbound.rs         # contract: accept valid, reject invalid domain

frontend/
├── src/pages/outbound/resources.ts        # one FieldSpec (submission-only via showWhen) + client type
└── tests/                                  # Vitest: field visible for submission, validation

tests/e2e-behavior/                         # behavioral scenario vs real kumod (reject/allow/exempt)
docs/                                        # OpenAPI/listener doc delta if applicable
```

**Structure Decision**: Existing web-app workspace; this feature is a thin vertical slice across the
already-present listener config path (entity → snapshot → DB → renderer → API → frontend) plus the
policy render tests and one behavioral e2e scenario. No new crate or module is introduced
(constitution VI — ride existing focused modules).

## Complexity Tracking

> No constitution violations. Section intentionally empty.
