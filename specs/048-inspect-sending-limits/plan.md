# Implementation Plan: Effective sending limits

**Feature** `048-inspect-sending-limits` · 2027-01-01 · [Specification](spec.md)

## Summary

An operator can tell which restrictions apply to a sending source and why a cluster appears slower than configured. Integrate with 047 source details and 028 shared limits.

iris-workers warmup::limit_parts checks adopted snapshots including maintenance. Reuse this calculation and iris-core node_limit. Counting deliveries would miss other attempts and cannot reconstruct token availability.

## Technical Context

- **Platform** — Linux, Vue 3, TypeScript, Vue Router and Vitest. Rust stable, Tokio, axum, sqlx, PostgreSQL/TimescaleDB and Redis back existing services.
- **Storage** — Use existing read models and session-local state. No migration.
- **Scope and performance** — Use one timestamped snapshot per request. Batch adoption reads where available and avoid one remote request per table row.
- **Test strategy** — Use two nodes including one in maintenance, one running schedule, staggered adoption and a local connection cap. Simulate missing counters and Valkey loss through fixtures only.

## Constitution Check

Design passes before and after contract review. Implementation gates remain open.

- I and IV — preserve legacy workflows and REST contracts. Propose GET /api/v1/sending-ips/{id}/limits with optional node_id. Validate inputs and synchronize OpenAPI, client and error envelopes for any additive changes.
- II and VI — typed boundaries, explicit errors and cohesive modules under 800 lines. Keep storage behind repository traits and avoid unsafe code.
- III — confirm red unit, real-service integration and contract or browser tests before each implementation. No skipped required storage checks. Require at least 80% line coverage per crate without regression.
- V — compare generated policy bytes with the baseline fixture. Preserve validation, preview and rollback.
- VII and VIII — enforce authorization server-side, record privileged actions and outcomes, redact secrets and require security review of sensitive paths.

## Project Structure

### Documentation (this feature)

[Research](research.md) · [Data model](data-model.md) · [Interface](contracts/interface.md) · [Validation](quickstart.md) · [Tasks](tasks.md)

### Source Code (repository root)

- `crates/iris-core/src/effective_limits.rs` — Define evidence types and factor out the existing allocation calculation for reuse by workers and API.
- `crates/iris-api/src/handlers/sending_ips.rs` — Assemble timestamped source evidence from adopted configuration, warm-up and available counters, register the endpoint in crates/iris-api/src/routes.rs.
- `frontend/src/pages/outbound/SendingIp.vue` — Present restrictions with units, active versus pending labels and unknown capacity reasons.
- `crates/iris-workers/src/warmup.rs` — Use the shared allocation helper and expose read-only adoption evidence through the sending IP handler.
- `frontend/src/components/LimitBreakdown.vue` — Show split and shared examples, degraded state, authorized node drill-down and refresh.

## Delivery sequence

1. Reproduce the baseline and lock compatibility with tests in `crates/iris-api/tests/contract/warmup.rs`.
2. Deliver US1 independently. Inspect a VMTA with a daily allowance, hourly rate and connection cap. Remove counter evidence and check that remaining capacity becomes unknown.
3. Add US2. Toggle sharing in a two-node fixture. Inspect before apply, after one adopts, after both adopt and during loss of counter access. Confirm no change to mail handling.
4. Check negative cases before rollout. A stale reading must never imply unlimited capacity. An inactive source, no schedule and exhausted allowance are distinct. Inspection cannot restart a node or consume quota.

## Complexity Tracking

No constitutional exception. Revert the navigation integration while retaining original routes and underlying services.
