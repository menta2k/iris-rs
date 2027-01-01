# Tasks: Effective delivery policy lookup

[Spec](spec.md) · [Plan](plan.md) · [Contract](contracts/interface.md) · [Field definitions](data-model.md) · [Validation](quickstart.md)

## Phase 1: Setup

- [x] T001 Confirm the baseline and record fixture identifiers in `specs/049-inspect-delivery-policy/quickstart.md`. Seed two retained revisions, one changed TLS policy, a weighted group, a fallback and a header-based rule. Include a role without history or suppression access.

## Phase 2: Foundational prerequisites

- [x] T002 Freeze current access, response shape and legacy behavior in `crates/iris-api/tests/contract/simulator.rs` using the isolated fixture. Verify allowed and denied roles before adding new behavior.
- [x] T003 Add a reusable fixture for the two workflows to `frontend/e2e/admin-inspect-delivery-policy.spec.ts`, including a missing target and an unauthorized caller. Verify the fixture cannot touch live mail.

## Phase 3: User Story 1 — Explain one destination (P1)

**Goal** — Accept a destination and optional source, node, sender, listener and message conditions. Show the matched rule or fallback, possible VMTAs, shares, TLS, shaping and relevant limits.

**Independent test** — Simulate default routing, a header condition with and without the header and a weighted group. Check possible sources and excluded choices. All four cases agree with existing simulation fixtures and create zero outbound messages or configuration changes.

### Tests first

- [x] T004 [P] [US1] Write the failing unit cases for `Lookup.context` from [data-model.md](data-model.md) in `frontend/tests/inspect-delivery-policy.spec.ts`, including missing and invalid values.
- [x] T005 [P] [US1] Reproduce the independent test above in `frontend/e2e/admin-inspect-delivery-policy.spec.ts`. Assert the observable result and absence of unintended changes.
- [x] T006 [P] [US1] Exercise the access boundary with real storage in `crates/iris-api/tests/contract/simulator.rs`. Verify the authorized baseline, denied scope and incomplete fixture. Confirm the new workflow fails before implementation.

### Implementation

- [x] T007 [US1] Model lookup inputs and candidate explanations with explicit unknown and unmatched states in `frontend/src/services/simulator.ts`. Follow [data-model.md](data-model.md) for `Lookup.context`.
- [x] T008 [US1] Expose proven source and policy evidence through existing isolated runs and preserve all current redaction rules in `crates/iris-api/src/handlers/simulator.rs`. Follow [data-model.md](data-model.md) for `Lookup.context`.
- [x] T009 [US1] Add destination entry points from Routing and Delivery policy, explain missing context and preserve saved tests in `frontend/src/pages/tools/Simulator.vue`. Follow [data-model.md](data-model.md) for `Lookup.context`.

**Checkpoint** — FR-001 and FR-002 pass SC-001 in isolation. When a decision depends on missing data, request that context or show uncertainty. Distinguish a possible source from a guaranteed one. A source filter must never force an impossible route.

## Phase 4: User Story 2 — Compare policy revisions (P2)

**Goal** — Compare active and pending results using the same inputs and node. Support a retained historical version and show which facts still describe current runtime state.

**Independent test** — Compare two revisions with a TLS change and one unchanged route, then try a removed revision and a limited operator. The one known change is identified without extra changes and no restricted data appears in either result.

### Tests first

- [x] T010 [P] [US2] Write the failing unit cases for `Comparison.target` from [data-model.md](data-model.md) in `frontend/tests/inspect-delivery-policy.spec.ts`, including missing and invalid values.
- [x] T011 [P] [US2] Reproduce the independent test above in `frontend/e2e/admin-inspect-delivery-policy.spec.ts`. Assert the observable result and absence of unintended changes.
- [x] T012 [P] [US2] Exercise the access boundary with real storage in `crates/iris-api/tests/contract/simulator.rs`. Verify repeat, failure and stale evidence cases. Confirm the new workflow fails before implementation.

### Implementation

- [x] T013 [US2] Compare pinned revisions by candidate and field, separating live evidence from simulated configuration in `frontend/src/components/SimulationResult.vue`. Follow [data-model.md](data-model.md) for `Comparison.target`.
- [x] T014 [US2] Wire historical selection, version and rule links, cancellation and expired-version recovery in `frontend/src/pages/tools/Simulator.vue`. Follow [data-model.md](data-model.md) for `Comparison.target`.

**Checkpoint** — FR-003 and FR-004 pass SC-002 in isolation. Show changed decisions, rule and version links, unsupported behavior and provenance. Respect permissions for history, suppression and inbound details and retain saved test functionality.

## Phase 5: Polish and cross-cutting checks

- [x] T015 Exercise FR-005 and FR-006 against `frontend/e2e/admin-inspect-delivery-policy.spec.ts` including denied access, stale state, redaction and audit. A stored blueprint name alone cannot establish that it was applied. A deleted version or unobserved automation rate stays unavailable. Do not mix simulated and historical facts.
- [x] T016 Verify route registration, typed errors, OpenAPI and client parity against `crates/iris-api/src/lib.rs`. Bound work to two isolated evaluations per comparison, each using existing simulator limits. New evidence must never alter rendering.
- [x] T017 Run `specs/049-inspect-delivery-policy/quickstart.md`, formatting, Clippy, policy byte comparison and per-crate coverage. Document the workflow and rollback in `docs/release-notes.md` and record evidence for SC-001–003.

## Dependencies & Execution Order

Use 043 navigation and 019 simulation. Enrich results with 048 only when available. Complete T001–T003 first. T004–T006 must establish the first red tests before T007–T009. Then T010–T012 precede T013–T014. Finish with T015–T017.

## Parallel examples

- US1 — T004 and T005 can build independent fixtures in separate files alongside T006.
- US2 — T010 and T011 can run alongside T012 with independent test data.

## Implementation strategy

Deliver **Explain one destination** as the first reviewable increment. Preserve the existing path through release checks. Add **Compare policy revisions** using the same contracts, then repeat both independent tests. Complete all safety checks before enabling the combined workflow.
