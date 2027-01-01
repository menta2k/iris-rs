# Implementation Plan: Effective delivery policy lookup

**Feature** `049-inspect-delivery-policy` · 2027-01-01 · [Specification](spec.md)

## Summary

An operator can explain how a destination would be handled before sending a message or applying a change. Use 043 navigation and 019 simulation. Enrich results with 048 only when available.

Use the isolated simulator in crates/iris-simulator/src/prelude.lua and policy_of in crates/iris-policy/src/history.rs. A second rule engine or live network trial would introduce divergent results and side effects.

## Technical Context

- **Platform** — Linux, Vue 3, TypeScript, Vue Router and Vitest. Rust stable, Tokio, axum, sqlx, PostgreSQL/TimescaleDB and Redis back existing services.
- **Storage** — Use existing read models and session-local state. No migration.
- **Scope and performance** — Bound work to two isolated evaluations per comparison, each using existing simulator limits. New evidence must never alter rendering.
- **Test strategy** — Seed two retained revisions, one changed TLS policy, a weighted group, a fallback and a header-based rule. Include a role without history or suppression access.

## Constitution Check

Design passes before and after contract review. Implementation gates remain open.

- I and IV — preserve legacy workflows and REST contracts. Reuse POST /api/v1/simulator/run with routing:read, existing historical vmta:read checks and suppression and webhook redaction. Validate inputs and synchronize OpenAPI, client and error envelopes for any additive changes.
- II and VI — typed boundaries, explicit errors and cohesive modules under 800 lines. Keep storage behind repository traits and avoid unsafe code.
- III — confirm red unit, real-service integration and contract or browser tests before each implementation. No skipped required storage checks. Require at least 80% line coverage per crate without regression.
- V — compare generated policy bytes with the baseline fixture. Preserve validation, preview and rollback.
- VII and VIII — enforce authorization server-side, record privileged actions and outcomes, redact secrets and require security review of sensitive paths.

## Project Structure

### Documentation (this feature)

[Research](research.md) · [Data model](data-model.md) · [Interface](contracts/interface.md) · [Validation](quickstart.md) · [Tasks](tasks.md)

### Source Code (repository root)

- `frontend/src/services/simulator.ts` — Model lookup inputs and candidate explanations with explicit unknown and unmatched states.
- `crates/iris-api/src/handlers/simulator.rs` — Expose proven source and policy evidence through existing isolated runs and preserve all current redaction rules.
- `frontend/src/pages/tools/Simulator.vue` — Add destination entry points from Routing and Delivery policy, explain missing context and preserve saved tests.
- `frontend/src/components/SimulationResult.vue` — Compare pinned revisions by candidate and field, separating live evidence from simulated configuration.
- `frontend/src/pages/tools/Simulator.vue` — Wire historical selection, version and rule links, cancellation and expired-version recovery.

## Delivery sequence

1. Reproduce the baseline and lock compatibility with tests in `crates/iris-api/tests/contract/simulator.rs`.
2. Deliver US1 independently. Simulate default routing, a header condition with and without the header and a weighted group. Check possible sources and excluded choices.
3. Add US2. Compare two revisions with a TLS change and one unchanged route, then try a removed revision and a limited operator.
4. Check negative cases before rollout. A stored blueprint name alone cannot establish that it was applied. A deleted version or unobserved automation rate stays unavailable. Do not mix simulated and historical facts.

## Complexity Tracking

No constitutional exception. Revert the navigation integration while retaining original routes and underlying services.
