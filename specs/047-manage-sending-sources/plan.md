# Implementation Plan: VMTA and sending IP management

**Feature** `047-manage-sending-sources` · 2027-01-01 · [Specification](spec.md)

## Summary

An operator can inspect a sending identity and manage its warm-up without looking up the address again. Use 043 navigation, 016 warm-up and 028 shared limits.

SendingIp already shows history and Warmup owns schedule actions. Reuse sendingIps.ts and share the controls. Avoid merging VMTA records by IP because warm-ups reference VMTA IDs.

## Technical Context

- **Platform** — Linux, Vue 3, TypeScript, Vue Router and Vitest. Rust stable, Tokio, axum, sqlx, PostgreSQL/TimescaleDB and Redis back existing services.
- **Storage** — Use existing read models and session-local state. No migration.
- **Scope and performance** — Invalidate both views after a write. Recheck entity and schedule ownership on submit to avoid stale edits.
- **Test strategy** — Set up two VMTA IDs on the same address, a disabled source, a legacy unassigned schedule, a default route and two group memberships. Keep a second session for concurrent edits.

## Constitution Check

Design passes before and after contract review. Implementation gates remain open.

- I and IV — preserve legacy workflows and REST contracts. Preserve /outbound/vmtas, /outbound/groups, /outbound/sending-ips/:id and /outbound/warmup. Validate inputs and synchronize OpenAPI, client and error envelopes for any additive changes.
- II and VI — typed boundaries, explicit errors and cohesive modules under 800 lines. Keep storage behind repository traits and avoid unsafe code.
- III — confirm red unit, real-service integration and contract or browser tests before each implementation. No skipped required storage checks. Require at least 80% line coverage per crate without regression.
- V — compare generated policy bytes with the baseline fixture. Preserve validation, preview and rollback.
- VII and VIII — enforce authorization server-side, record privileged actions and outcomes, redact secrets and require security review of sensitive paths.

## Project Structure

### Documentation (this feature)

[Research](research.md) · [Data model](data-model.md) · [Interface](contracts/interface.md) · [Validation](quickstart.md) · [Tasks](tasks.md)

### Source Code (repository root)

- `frontend/src/services/sendingIps.ts` — Join permitted source data by VMTA ID and preserve disabled and unassigned entries.
- `frontend/src/pages/outbound/SendingIps.vue` — Add shared selection across VMTA, group and IP lists with explicit empty and partial states.
- `frontend/src/pages/outbound/SendingIp.vue` — Render identity details, dependencies before disable and scoped provider and activity links.
- `frontend/src/components/WarmupControls.vue` — Extract schedule actions, progress, history and pause reasons from frontend/src/pages/outbound/Warmup.vue.
- `frontend/src/pages/outbound/Warmup.vue` — Use the same controls on list and detail, guard stale mutations and refetch affected views.

## Delivery sequence

1. Reproduce the baseline and lock compatibility with tests in `crates/iris-api/tests/contract/warmup.rs`.
2. Deliver US1 independently. Create two identities sharing an address, a disabled identity and an orphan schedule. Select each and compare its groups and dependent routes before cancelling a disable.
3. Add US2. Pause and resume an eligible test schedule, inspect its history from both entry points and try the same action as a viewer.
4. Check negative cases before rollout. A removed source, null assignment or changed schedule blocks stale actions. A VMTA name or shared IP alone cannot authorize an edit.

## Complexity Tracking

No constitutional exception. Revert the navigation integration while retaining original routes and underlying services.
