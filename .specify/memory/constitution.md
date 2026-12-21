<!--
Sync Impact Report
==================
Version change: (none / template) → 1.0.0
Bump rationale: Initial ratification of the iris-rs constitution (first concrete version).
Modified principles: N/A (initial adoption)
Added sections:
  - Core Principles (I–VIII)
  - Technology Constraints
  - Development Workflow & Quality Gates
  - Governance
Removed sections: none
Templates reviewed:
  - .specify/templates/plan-template.md ✅ (Constitution Check gate compatible)
  - .specify/templates/spec-template.md ✅ (no constitution-specific tokens)
  - .specify/templates/tasks-template.md ✅ (TDD ordering compatible with Principle III)
Deferred TODOs: none
-->

# iris-rs Constitution

iris-rs is a from-scratch Rust rewrite of the Go project `menta2k/iris`: an administration UI
and control plane for KumoMTA. This constitution governs how the rewrite is designed, built, and
maintained. Its overriding purpose is **functional parity** with the original product while
adopting idiomatic, safe, well-tested Rust.

## Core Principles

### I. Functional Parity First (NON-NEGOTIABLE)

Every user-facing feature, workflow, and observable behavior of the original iris MUST be preserved
in iris-rs. Parity is defined by behavior, not implementation: the remake MAY use different
internal structures, libraries, APIs, and algorithms, but a user or operator MUST be able to
accomplish every task the original supported, with equivalent outcomes.

- The original's feature set is the authoritative requirements baseline; any intentional omission
  or change MUST be recorded in the spec with explicit justification and user sign-off.
- "Improvement" is not license to drop behavior: a redesigned REST route still MUST expose the
  same capability as the RPC it replaces.
- Rationale: The project's reason to exist is a faithful replacement; silent behavior loss is the
  primary risk of a rewrite.

### II. Rust Safety & Idioms

Code MUST be idiomatic, memory-safe Rust. `unsafe` is forbidden unless accompanied by a comment
justifying necessity and documenting the invariants upheld; such blocks MUST be isolated and
reviewed. Data MUST be immutable by default — construct new values rather than mutating shared
state. Domain invariants MUST be encoded in the type system (newtypes, enums, non-empty
constructors) so that illegal states are unrepresentable at compile time where practical.

- Errors MUST be explicit (`Result`, typed error enums with `thiserror`/equivalent); no silent
  discards, no `unwrap`/`expect` on fallible paths outside tests and provable invariants.
- Public boundaries (API handlers, repository traits, workers) MUST have precise, documented types.
- Rationale: The rewrite's value proposition includes the safety and maintainability Rust affords;
  circumventing it forfeits that value.

### III. Test-First (NON-NEGOTIABLE)

Development follows TDD: a failing test is written and confirmed red before implementation, then
made green, then refactored. Three test layers are REQUIRED and MUST exist before a feature is
considered done:

- **Unit** — pure functions, renderers, validators, domain logic.
- **Integration** — repositories against a real Postgres/TimescaleDB and Redis, worker stream
  consumption, service handlers.
- **Contract/E2E** — HTTP API contracts and critical end-to-end flows (login→MFA, config
  apply→reload, log ingest→mail record, bounce→suppression).

Minimum line coverage is 80% per crate; coverage MUST NOT regress. Tests MUST be deterministic and
isolated. Fix the implementation, not the test, unless the test is demonstrably wrong.

### IV. Clean REST API Boundary

The backend exposes a clean HTTP/JSON REST API. Routes MAY be redesigned and are NOT required to be
byte-compatible with the original Kratos gRPC/HTTP gateway. Regardless of shape, the API MUST:

- Validate every request at the boundary with schema-based validation; never trust external input.
- Use a consistent response envelope and consistent, documented error codes (including
  `PERMISSION_DENIED` semantics equivalent to the original 403 behavior).
- Be documented as a machine-readable contract (OpenAPI) kept in sync with the implementation and
  with the frontend's client.
- Rationale: A narrow, validated, documented boundary is where correctness and security are won.

### V. Robust, Deterministic Policy Generation

The KumoMTA policy that iris-rs produces MUST be generated from a typed configuration model, not by
fragile ad-hoc string concatenation. Generation MUST be:

- **Deterministic** — the same configuration snapshot always produces identical output bytes.
- **Validated** — output is lint/validity-checked before it is offered or applied; an invalid
  policy is flagged, never silently written.
- **Previewable and reversible** — operators can preview output and a checksum before apply, and
  the reload-vs-restart distinction MUST be detected and surfaced.
- Rationale: Policy generation drives a live MTA; a rendering bug can break mail flow. The original's
  string-based approach was fragile — the rewrite MUST be structurally safer.

### VI. Small, Focused Modules

Prefer many small, cohesive crates/modules over few large ones, organized by feature/domain rather
than by technical layer alone. Guidance: files typically 200–400 lines, 800 maximum; functions
under ~50 lines; nesting depth under 5. High cohesion, low coupling; business logic depends on
abstract repository traits, not concrete storage. No hardcoded values — use constants or config.

### VII. Observability & Auditability

The system MUST be debuggable and accountable in production:

- Structured logging (tracing) with levels and context on every meaningful operation and error.
- Every privileged or state-changing action (config apply, user/role change, credential change,
  queue/service control) MUST be recorded in the audit log, as in the original.
- Config rendering, apply results, and worker health MUST be observable (checksums, status,
  error logs). Errors are never silently swallowed.

### VIII. Security by Default

Security controls from the original MUST be preserved and enforced server-side:

- RBAC with fine-grained permissions checked on the server before every protected operation; the
  frontend hiding controls is presentation only, never the enforcement point.
- Authentication: password login, TOTP MFA, and signed stateless sessions, with safe first-admin
  bootstrap.
- Secrets (mailbox passwords, injection credentials, session secret, API keys) MUST be encrypted at
  rest (AES-GCM or stronger) and MUST NOT be logged or returned in API responses.
- No secrets in source control; required secrets validated at startup. All input validated at
  system boundaries.

## Technology Constraints

- **Language/runtime:** Rust (stable), async on Tokio; HTTP via axum (or equivalent typed async
  framework). No native gRPC server is required.
- **Storage:** PostgreSQL/TimescaleDB for configuration tables, event hypertables, and continuous
  aggregates; migrations are versioned SQL applied on startup when configured. Redis (Streams) for
  the event bus, in-process command queues, and the write-through suppression cache.
- **MTA integration:** KumoMTA (`kumod`); iris-rs renders its policy and drives reload/restart. A
  stub mode MUST allow the backend to run with no live MTA or scanner for development and tests.
- **Frontend:** Vue 3 + TypeScript, rebuilt fresh against the new REST API; it consumes the OpenAPI
  contract and enforces nothing security-critical on its own.
- **External integrations to preserve:** rspamd (spam scanning), Prometheus (dashboard metrics),
  ACME/Let's Encrypt (certificate issuance + renewal), IMAP/POP3 (inbox monitoring), optional LLM
  (subject/header classification), and a GreenArrow-compatible mail injection listener.

## Development Workflow & Quality Gates

- **Spec-driven:** Work flows through Spec Kit — constitution → specify → plan → tasks → implement.
  Features are specified and planned before code; the plan includes a Constitution Check gate.
- **Parity traceability:** Each spec requirement SHOULD trace to the original iris behavior it
  preserves (doc, RPC, page, or worker), so parity can be audited.
- **TDD ordering:** Tests precede implementation (Principle III). Contract tests precede handler
  code; integration tests precede repository code.
- **Review gates before merge:** build + clippy clean (no warnings in CI), `cargo fmt`, all tests
  green, coverage ≥ 80% and not regressed, no secrets committed, audit entries present for new
  privileged actions. Security-sensitive changes get an explicit security review.
- **Immutability & error-handling checklists** from Principles II and VII are part of review.

## Governance

This constitution supersedes ad-hoc practice for iris-rs. When guidance conflicts, this document
wins; unresolved conflicts are escalated to the project owner.

- **Amendments:** Proposed via PR editing this file, with rationale and a version bump. Changes that
  remove or redefine a principle require owner approval.
- **Versioning (semantic):** MAJOR = backward-incompatible governance/principle removal or
  redefinition; MINOR = new principle/section or materially expanded guidance; PATCH =
  clarifications and non-semantic refinements.
- **Compliance review:** Plans MUST pass the Constitution Check gate; PRs MUST satisfy the Quality
  Gates above. Violations are either fixed or recorded as an explicit, justified exception in the
  plan's Complexity Tracking.
- **Parity audits:** Before a release claiming parity, a checklist MUST confirm each original
  feature domain is covered or its omission is documented and approved.

**Version**: 1.0.0 | **Ratified**: 2026-12-02 | **Last Amended**: 2026-12-02
