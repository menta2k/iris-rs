# Tasks: Effective sending limits

[Spec](spec.md) · [Plan](plan.md) · [Contract](contracts/interface.md) · [Field definitions](data-model.md) · [Validation](quickstart.md)

## Phase 1: Setup

- [x] T001 Confirm the baseline and record fixture identifiers in `specs/048-inspect-sending-limits/quickstart.md`. Use two nodes including one in maintenance, one running schedule, staggered adoption and a local connection cap. Simulate missing counters and Valkey loss through fixtures only.

## Phase 2: Foundational prerequisites

- [x] T002 Freeze current access, response shape and legacy behavior in `crates/iris-api/tests/contract/warmup.rs` using the isolated fixture. Verify allowed and denied roles before adding new behavior.
- [x] T003 Add a reusable fixture for the two workflows to `frontend/e2e/admin-inspect-sending-limits.spec.ts`, including a missing target and an unauthorized caller. Verify the fixture cannot touch live mail.

## Phase 3: User Story 1 — Explain the current restriction (P1)

**Goal** — Show the selected VMTA and node, configured and applied rates, daily warm-up allowance, burst and connection limits with units, origin and observation time.

**Independent test** — Inspect a VMTA with a daily allowance, hourly rate and connection cap. Remove counter evidence and check that remaining capacity becomes unknown. Every displayed limit has a unit, origin and timestamp or explicit unavailable reason. Zero fabricated remaining counts.

### Tests first

- [x] T004 [P] [US1] Write the failing unit cases for `Limit.measure` from [data-model.md](data-model.md) in `frontend/tests/inspect-sending-limits.spec.ts`, including missing and invalid values.
- [x] T005 [P] [US1] Reproduce the independent test above in `frontend/e2e/admin-inspect-sending-limits.spec.ts`. Assert the observable result and absence of unintended changes.
- [x] T006 [P] [US1] Exercise the access boundary with real storage in `crates/iris-api/tests/contract/warmup.rs`. Verify the authorized baseline, denied scope and incomplete fixture. Confirm the new workflow fails before implementation.

### Implementation

- [x] T007 [US1] Define evidence types and factor out the existing allocation calculation for reuse by workers and API in `crates/iris-core/src/effective_limits.rs`. Follow [data-model.md](data-model.md) for `Limit.measure`.
- [x] T008 [US1] Assemble timestamped source evidence from adopted configuration, warm-up and available counters, register the endpoint in crates/iris-api/src/routes.rs in `crates/iris-api/src/handlers/sending_ips.rs`. Follow [data-model.md](data-model.md) for `Limit.measure`.
- [x] T009 [US1] Present restrictions with units, active versus pending labels and unknown capacity reasons in `frontend/src/pages/outbound/SendingIp.vue`. Follow [data-model.md](data-model.md) for `Limit.measure`.

**Checkpoint** — FR-001 and FR-002 pass SC-001 in isolation. Explain the controlling limit among comparable constraints and display independent constraints separately. Label shaping, absent observations and unknown values. Show used and remaining allowance only from trustworthy counters for that window.

## Phase 4: User Story 2 — Explain cluster disagreement (P2)

**Goal** — Show whether nodes share or divide the daily allowance, which nodes have adopted the change, how many participate and which nodes still need attention.

**Independent test** — Toggle sharing in a two-node fixture. Inspect before apply, after one adopts, after both adopt and during loss of counter access. Confirm no change to mail handling. All four stages agree with the existing allocation calculation and identify incomplete evidence.

### Tests first

- [x] T010 [P] [US2] Write the failing unit cases for `Allocation.parts` from [data-model.md](data-model.md) in `frontend/tests/inspect-sending-limits.spec.ts`, including missing and invalid values.
- [x] T011 [P] [US2] Reproduce the independent test above in `frontend/e2e/admin-inspect-sending-limits.spec.ts`. Assert the observable result and absence of unintended changes.
- [x] T012 [P] [US2] Exercise the access boundary with real storage in `crates/iris-api/tests/contract/warmup.rs`. Verify repeat, failure and stale evidence cases. Confirm the new workflow fails before implementation.

### Implementation

- [x] T013 [US2] Use the shared allocation helper and expose read-only adoption evidence through the sending IP handler in `crates/iris-workers/src/warmup.rs`. Follow [data-model.md](data-model.md) for `Allocation.parts`.
- [x] T014 [US2] Show split and shared examples, degraded state, authorized node drill-down and refresh in `frontend/src/components/LimitBreakdown.vue`. Follow [data-model.md](data-model.md) for `Allocation.parts`.

**Checkpoint** — FR-003 and FR-004 pass SC-002 in isolation. Report maintenance nodes, missing snapshots, unavailable Valkey and partial rollout without claiming the saved setting is active everywhere. Provide a permission-aware link to deployment status.

## Phase 5: Polish and cross-cutting checks

- [x] T015 Exercise FR-005 and FR-006 against `frontend/e2e/admin-inspect-sending-limits.spec.ts` including denied access, stale state, redaction and audit. A stale reading must never imply unlimited capacity. An inactive source, no schedule and exhausted allowance are distinct. Inspection cannot restart a node or consume quota.
- [x] T016 Verify route registration, typed errors, OpenAPI and client parity against `crates/iris-api/src/lib.rs`. Use one timestamped snapshot per request. Batch adoption reads where available and avoid one remote request per table row.
- [x] T017 Run `specs/048-inspect-sending-limits/quickstart.md`, formatting, Clippy, policy byte comparison and per-crate coverage. Document the workflow and rollback in `docs/release-notes.md` and record evidence for SC-001–003.

## Dependencies & Execution Order

Integrate with 047 source details and 028 shared limits. Complete T001–T003 first. T004–T006 must establish the first red tests before T007–T009. Then T010–T012 precede T013–T014. Finish with T015–T017.

## Parallel examples

- US1 — T004 and T005 can build independent fixtures in separate files alongside T006.
- US2 — T010 and T011 can run alongside T012 with independent test data.

## Implementation strategy

Deliver **Explain the current restriction** as the first reviewable increment. Preserve the existing path through release checks. Add **Explain cluster disagreement** using the same contracts, then repeat both independent tests. Complete all safety checks before enabling the combined workflow.
