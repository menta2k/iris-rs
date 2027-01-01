# Implementation Plan: Unified message search and investigation

**Feature** `044-unify-messages` · 2027-01-01 · [Specification](spec.md)

## Summary

A support operator can follow a delivery event to one investigation and return to the original search. Use 043 navigation and existing 041 investigations.

Messages.vue and MailLogs.vue both embed MessageTimeline. Reuse 041 investigation and the original event record. Reconstructing the history from a page of events loses attempts.

## Technical Context

- **Platform** — Linux, Vue 3, TypeScript, Vue Router and Vitest. Rust stable, Tokio, axum, sqlx, PostgreSQL/TimescaleDB and Redis back existing services.
- **Storage** — Use existing read models and session-local state. No migration.
- **Scope and performance** — Keep one live subscription per open list. Never push raw SMTP data into history or retain it after logout.
- **Test strategy** — Seed one recipient with two deferrals followed by delivery, a second message without facts and a retained configuration. Use the existing stream mock for two new events.

## Constitution Check

Design passes before and after contract review. Implementation gates remain open.

- I and IV — preserve legacy workflows and REST contracts. Keep /operations/messages and /operations/mail-logs. Validate inputs and synchronize OpenAPI, client and error envelopes for any additive changes.
- II and VI — typed boundaries, explicit errors and cohesive modules under 800 lines. Keep storage behind repository traits and avoid unsafe code.
- III — confirm red unit, real-service integration and contract or browser tests before each implementation. No skipped required storage checks. Require at least 80% line coverage per crate without regression.
- V — compare generated policy bytes with the baseline fixture. Preserve validation, preview and rollback.
- VII and VIII — enforce authorization server-side, record privileged actions and outcomes, redact secrets and require security review of sensitive paths.

## Project Structure

### Documentation (this feature)

[Research](research.md) · [Data model](data-model.md) · [Interface](contracts/interface.md) · [Validation](quickstart.md) · [Tasks](tasks.md)

### Source Code (repository root)

- `frontend/src/services/investigation.ts` — Define shared search criteria and identifier resolution using the existing message and observe services.
- `frontend/src/pages/operations/Messages.vue` — Bind grouped results, search, pagination and return state to the shared tabs.
- `frontend/src/pages/operations/MailLogs.vue` — Retain pause and filtering, close inactive streams, preserve raw event evidence and expose the direct investigation action.
- `frontend/src/components/MessageTimeline.vue` — Share timeline and evidence sections with the compact view and handle incomplete recording.
- `frontend/src/pages/operations/Investigation.vue` — Render authorized entity links and restore the correct list, focus and historical version.

## Delivery sequence

1. Reproduce the baseline and lock compatibility with tests in `crates/iris-api/tests/contract/investigation.rs`.
2. Deliver US1 independently. Search for a recipient with three attempts. Switch to Live events, pause during two arrivals, resume and return to Search. Verify the grouped row, event rows and original filters.
3. Add US2. Open the same fixture from both lists. Compare its timeline and version, then go Back. Repeat with recording disabled and a deleted rule.
4. Check negative cases before rollout. An event without a usable message identifier still opens raw details. A missing historical fact stays unknown. Changing tabs during a late response must never replace a newer selection.

## Complexity Tracking

No constitutional exception. Revert the navigation integration while retaining original routes and underlying services.
