# Implementation Plan: Bounce classification and suppression decisions

**Feature** `046-explain-suppressions` · 2027-01-01 · [Specification](spec.md)

## Summary

A deliverability operator can explain a refusal and inspect the address decision without repeating a test. Use 043 navigation and 037 suppression causes.

Both BounceRules.vue and SuppressionCauses.vue call testBounceRules. Use the existing evaluator once and preserve assigned_by as well as rule. A separate client classifier would drift from production.

## Technical Context

- **Platform** — Linux, Vue 3, TypeScript, Vue Router and Vitest. Rust stable, Tokio, axum, sqlx, PostgreSQL/TimescaleDB and Redis back existing services.
- **Storage** — Use existing read models and session-local state. No migration.
- **Scope and performance** — Bound previews to 100 records. A preview uses the same classifier with an in-memory draft. No per-recipient suppression mutation or persisted draft.
- **Test strategy** — Use synthetic 452 mailbox full, 550 unknown recipient and sender-policy replies. Supply two recorded answers where a draft pattern changes only one. Include a mail-only and a suppression-only operator.

## Constitution Check

Design passes before and after contract review. Implementation gates remain open.

- I and IV — preserve legacy workflows and REST contracts. Keep /bounce-rules/test and existing list URLs. Validate inputs and synchronize OpenAPI, client and error envelopes for any additive changes.
- II and VI — typed boundaries, explicit errors and cohesive modules under 800 lines. Keep storage behind repository traits and avoid unsafe code.
- III — confirm red unit, real-service integration and contract or browser tests before each implementation. No skipped required storage checks. Require at least 80% line coverage per crate without regression.
- V — compare generated policy bytes with the baseline fixture. Preserve validation, preview and rollback.
- VII and VIII — enforce authorization server-side, record privileged actions and outcomes, redact secrets and require security review of sensitive paths.

## Project Structure

### Documentation (this feature)

[Research](research.md) · [Data model](data-model.md) · [Interface](contracts/interface.md) · [Validation](quickstart.md) · [Tasks](tasks.md)

### Source Code (repository root)

- `frontend/src/services/bounceRules.ts` — Map rule, assigned cause, thresholds and unknown evidence from the server result and current policy.
- `frontend/src/components/BounceTester.vue` — Replace both Try an answer forms with one accessible read-only tester and clear transient replies on exit.
- `frontend/src/pages/outbound/CrudList.vue` — Wire the bounce row action and five existing pages, respecting mail and suppression read permissions separately.
- `crates/iris-api/src/handlers/bounce_rules.rs` — Implement bounded draft comparison using iris-core cause and rule logic, register in crates/iris-api/src/routes.rs and document the contract.
- `frontend/src/pages/operations/BounceRules.vue` — Present comparison before save and link recorded decisions to frontend/src/pages/domain-safety/Suppressions.vue without modifying history.

## Delivery sequence

1. Reproduce the baseline and lock compatibility with tests in `crates/iris-api/tests/contract/bounce_rules.rs`.
2. Deliver US1 independently. Try mailbox full, invalid mailbox and blocked sender examples from all three entry points. Compare outcomes under the same settings, then check counts and audit history.
3. Add US2. Change a test rule, preview two known responses and cancel. Check historical decisions and an affected recipient. Verify a read-only user cannot change policy.
4. Check negative cases before rollout. An absent threshold, incomplete address history or unavailable cause is shown explicitly. Sender or infrastructure faults must retain existing recipient protection. Test input stays out of URLs and logs.

## Complexity Tracking

No constitutional exception. Revert the navigation integration while retaining original routes and underlying services.
