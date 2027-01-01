# Implementation Plan: Sending domain management

**Feature** `045-manage-sending-domains` · 2027-01-01 · [Specification](spec.md)

## Summary

A domain administrator can start setup once and maintain signing, DNS, routing and reports for that domain. Use 043 navigation and 038 domain setup.

DomainHealth currently owns rotation while Onboardings starts setup and DomainCheck handles arbitrary names. Join existing authorized inventories by exact normalized domain. A wizard-only inventory would hide legacy domains.

## Technical Context

- **Platform** — Linux, Vue 3, TypeScript, Vue Router and Vitest. Rust stable, Tokio, axum, sqlx, PostgreSQL/TimescaleDB and Redis back existing services.
- **Storage** — Use existing read models and session-local state. No migration.
- **Scope and performance** — Keep section failures local. Test a domain beyond the first inventory page and do not request unauthorized sources.
- **Test strategy** — Seed one partial setup, one key-only domain, two selectors on one active domain and DMARC reports for two domains. Give a second operator report access only.

## Constitution Check

Design passes before and after contract review. Implementation gates remain open.

- I and IV — preserve legacy workflows and REST contracts. Keep /domain-safety/health, /domain-safety/onboarding/:domain, /domain-safety/dkim, /domain-safety/domain-check and /operations/dmarc. Validate inputs and synchronize OpenAPI, client and error envelopes for any additive changes.
- II and VI — typed boundaries, explicit errors and cohesive modules under 800 lines. Keep storage behind repository traits and avoid unsafe code.
- III — confirm red unit, real-service integration and contract or browser tests before each implementation. No skipped required storage checks. Require at least 80% line coverage per crate without regression.
- V — compare generated policy bytes with the baseline fixture. Preserve validation, preview and rollback.
- VII and VIII — enforce authorization server-side, record privileged actions and outcomes, redact secrets and require security review of sensitive paths.

## Project Structure

### Documentation (this feature)

[Research](research.md) · [Data model](data-model.md) · [Interface](contracts/interface.md) · [Validation](quickstart.md) · [Tasks](tasks.md)

### Source Code (repository root)

- `frontend/src/services/domainInventory.ts` — Normalize authorized onboarding, health and DKIM sources, represent partial errors and page through inventory.
- `frontend/src/pages/domain-safety/Onboardings.vue` — Expose one inventory with progress and an Add or Resume action that reuses the setup handler.
- `frontend/src/pages/domain-safety/Onboarding.vue` — Keep wizard actions, direct links and activation confirmations within the selected domain.
- `frontend/src/pages/domain-safety/DomainHealth.vue` — Compose key rotation, history and scoped routing and report links with per-section access checks.
- `frontend/src/pages/domain-safety/DomainCheck.vue` — Prefill selected domain and selector, keep standalone checks and isolate periodic from current results.

## Delivery sequence

1. Reproduce the baseline and lock compatibility with tests in `crates/iris-api/tests/contract/onboarding.rs`.
2. Deliver US1 independently. Open a mixed inventory, enter an existing domain with a case variation, resume setup and reload. Confirm the same progress, keys and activation state.
3. Add US2. Select one of two domains, inspect its selector, route and report, rotate a test key through existing safeguards and run a check on an unregistered domain.
4. Check negative cases before rollout. Report data may be unavailable to a DKIM operator. A reports-only user retains the all-domain report list. Partial loading must show an unavailable source instead of suggesting a missing key.

## Complexity Tracking

No constitutional exception. Revert the navigation integration while retaining original routes and underlying services.
