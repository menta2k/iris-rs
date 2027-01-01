# Implementation Plan: Task navigation and contextual links

**Feature** `043-unify-navigation` · 2027-01-01 · [Specification](spec.md)

## Summary

An operator can find a familiar action under a shorter menu and return to the same working set. Start here. Keep existing pages working behind the new navigation until each consolidation ships.

NavSidebar.vue currently matches only titles. Use existing route records as tab destinations with a shared typed registry. Replacing URLs wholesale risks bookmarks and query loss.

## Technical Context

- **Platform** — Linux, Vue 3, TypeScript, Vue Router and Vitest. Rust stable, Tokio, axum, sqlx, PostgreSQL/TimescaleDB and Redis back existing services.
- **Storage** — Use existing read models and session-local state. No migration.
- **Scope and performance** — Verify route ownership and permission combinations against [navigation.md](contracts/navigation.md). Avoid fetching every tab to construct counts.
- **Test strategy** — Use an owner, mail-only, settings-only and signed-in account without resource permissions. Seed a paged result, a removed object, and an incident with a retained version.

## Constitution Check

Design passes before and after contract review. Implementation gates remain open.

- I and IV — preserve legacy workflows and REST contracts. Use the inventory as the compatibility contract. Validate inputs and synchronize OpenAPI, client and error envelopes for any additive changes.
- II and VI — typed boundaries, explicit errors and cohesive modules under 800 lines. Keep storage behind repository traits and avoid unsafe code.
- III — confirm red unit, real-service integration and contract or browser tests before each implementation. No skipped required storage checks. Require at least 80% line coverage per crate without regression.
- V — compare generated policy bytes with the baseline fixture. Preserve validation, preview and rollback.
- VII and VIII — enforce authorization server-side, record privileged actions and outcomes, redact secrets and require security review of sensitive paths.

## Project Structure

### Documentation (this feature)

[Research](research.md) · [Data model](data-model.md) · [Interface](contracts/interface.md) · [Validation](quickstart.md) · [Tasks](tasks.md) See the [complete navigation inventory](contracts/navigation.md).

### Source Code (repository root)

- `frontend/src/router/navigation.ts` — Define the typed destination and legacy label registry, with an exhaustive route fixture.
- `frontend/src/components/NavSidebar.vue` — Render authorized groups and aliases, mount a shared tab and breadcrumb shell from frontend/src/App.vue and reuse current lazy views.
- `frontend/src/router/index.ts` — Preserve old links and detail ownership, apply authorization and restore scroll without duplicating history entries.
- `frontend/src/router/context.ts` — Resolve entity links and safe fallback labels, track session-local list state and discard it on auth changes.
- `frontend/src/pages/operations/Investigation.vue` — Wire all inventory link cases at their source views, including version selection, dirty leave guards and focus restoration.

## Delivery sequence

1. Reproduce the baseline and lock compatibility with tests in `crates/iris-api/tests/contract/admin_access.rs`.
2. Deliver US1 independently. Open every old bookmark as an owner, then repeat with restricted roles. Each authorized bookmark opens its original action and denied pages reveal no records.
3. Add US2. Follow a filtered incident to its configuration, cancel a dirty exit, then return. Repeat for each entity type with missing and forbidden targets.
4. Check negative cases before rollout. A deleted identity, ambiguous historical name or expired version must never open a different current object. A group with zero visible tabs disappears.

## Complexity Tracking

No constitutional exception. Revert the navigation integration while retaining original routes and underlying services.
