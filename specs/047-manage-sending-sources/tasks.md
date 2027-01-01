# Tasks: VMTA and sending IP management

[Spec](spec.md) · [Plan](plan.md) · [Contract](contracts/interface.md) · [Field definitions](data-model.md) · [Validation](quickstart.md)

## Phase 1: Setup

- [x] T001 Confirm the baseline and record fixture identifiers in `specs/047-manage-sending-sources/quickstart.md`. Set up two VMTA IDs on the same address, a disabled source, a legacy unassigned schedule, a default route and two group memberships. Keep a second session for concurrent edits.

## Phase 2: Foundational prerequisites

- [x] T002 Freeze current access, response shape and legacy behavior in `crates/iris-api/tests/contract/warmup.rs` using the isolated fixture. Verify allowed and denied roles before adding new behavior.
- [x] T003 Add a reusable fixture for the two workflows to `frontend/e2e/admin-manage-sending-sources.spec.ts`, including a missing target and an unauthorized caller. Verify the fixture cannot touch live mail.

## Phase 3: User Story 1 — Identify the correct source (P1)

**Goal** — Provide VMTAs, Groups, IP health and Warm-up tabs. Show group memberships, addresses, health, configuration, warm-up progress, provider statistics and links to matching activity.

**Independent test** — Create two identities sharing an address, a disabled identity and an orphan schedule. Select each and compare its groups and dependent routes before cancelling a disable. All four fixture entries remain reachable and zero actions target the other identity.

### Tests first

- [x] T004 [P] [US1] Write the failing unit cases for `Source.vmtaId` from [data-model.md](data-model.md) in `frontend/tests/manage-sending-sources.spec.ts`, including missing and invalid values.
- [x] T005 [P] [US1] Reproduce the independent test above in `frontend/e2e/admin-manage-sending-sources.spec.ts`. Assert the observable result and absence of unintended changes.
- [x] T006 [P] [US1] Exercise the access boundary with real storage in `crates/iris-api/tests/contract/warmup.rs`. Verify the authorized baseline, denied scope and incomplete fixture. Confirm the new workflow fails before implementation.

### Implementation

- [x] T007 [US1] Join permitted source data by VMTA ID and preserve disabled and unassigned entries in `frontend/src/services/sendingIps.ts`. Follow [data-model.md](data-model.md) for `Source.vmtaId`.
- [x] T008 [US1] Add shared selection across VMTA, group and IP lists with explicit empty and partial states in `frontend/src/pages/outbound/SendingIps.vue`. Follow [data-model.md](data-model.md) for `Source.vmtaId`.
- [x] T009 [US1] Render identity details, dependencies before disable and scoped provider and activity links in `frontend/src/pages/outbound/SendingIp.vue`. Follow [data-model.md](data-model.md) for `Source.vmtaId`.

**Checkpoint** — FR-001 and FR-002 pass SC-001 in isolation. Preserve disabled sources, multiple identities sharing an IP and legacy schedules without a VMTA. Show known rule and group dependencies before disabling, with an explicit incomplete indicator if any are hidden.

## Phase 4: User Story 2 — Manage one schedule (P2)

**Goal** — Open schedule details and history from the selected VMTA or IP. Reuse edit, start, pause, resume, delete, plan proposal and protection settings with existing confirmations.

**Independent test** — Pause and resume an eligible test schedule, inspect its history from both entry points and try the same action as a viewer. The relevant schedule opens in one action and both views agree after each successful change.

### Tests first

- [x] T010 [P] [US2] Write the failing unit cases for `Schedule.state` from [data-model.md](data-model.md) in `frontend/tests/manage-sending-sources.spec.ts`, including missing and invalid values.
- [x] T011 [P] [US2] Reproduce the independent test above in `frontend/e2e/admin-manage-sending-sources.spec.ts`. Assert the observable result and absence of unintended changes.
- [x] T012 [P] [US2] Exercise the access boundary with real storage in `crates/iris-api/tests/contract/warmup.rs`. Verify repeat, failure and stale evidence cases. Confirm the new workflow fails before implementation.

### Implementation

- [x] T013 [US2] Extract schedule actions, progress, history and pause reasons from frontend/src/pages/outbound/Warmup.vue in `frontend/src/components/WarmupControls.vue`. Follow [data-model.md](data-model.md) for `Schedule.state`.
- [x] T014 [US2] Use the same controls on list and detail, guard stale mutations and refetch affected views in `frontend/src/pages/outbound/Warmup.vue`. Follow [data-model.md](data-model.md) for `Schedule.state`.

**Checkpoint** — FR-003 and FR-004 pass SC-002 in isolation. Explain applied, waiting for configuration, disabled, shaping-controlled and paused states. Refresh both list and detail after a change and keep the original selection.

## Phase 5: Polish and cross-cutting checks

- [x] T015 Exercise FR-005 and FR-006 against `frontend/e2e/admin-manage-sending-sources.spec.ts` including denied access, stale state, redaction and audit. A removed source, null assignment or changed schedule blocks stale actions. A VMTA name or shared IP alone cannot authorize an edit.
- [x] T016 Verify route and typed consumer compatibility in `frontend/src/router/index.ts`. Invalidate both views after a write. Recheck entity and schedule ownership on submit to avoid stale edits.
- [x] T017 Run `specs/047-manage-sending-sources/quickstart.md`, formatting, Clippy, policy byte comparison and per-crate coverage. Document the workflow and rollback in `docs/release-notes.md` and record evidence for SC-001–003.

## Dependencies & Execution Order

Use 043 navigation, 016 warm-up and 028 shared limits. Complete T001–T003 first. T004–T006 must establish the first red tests before T007–T009. Then T010–T012 precede T013–T014. Finish with T015–T017.

## Parallel examples

- US1 — T004 and T005 can build independent fixtures in separate files alongside T006.
- US2 — T010 and T011 can run alongside T012 with independent test data.

## Implementation strategy

Deliver **Identify the correct source** as the first reviewable increment. Preserve the existing path through release checks. Add **Manage one schedule** using the same contracts, then repeat both independent tests. Complete all safety checks before enabling the combined workflow.
