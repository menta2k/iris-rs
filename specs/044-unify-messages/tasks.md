# Tasks: Unified message search and investigation

[Spec](spec.md) · [Plan](plan.md) · [Contract](contracts/interface.md) · [Field definitions](data-model.md) · [Validation](quickstart.md)

## Phase 1: Setup

- [x] T001 Confirm the baseline and record fixture identifiers in `specs/044-unify-messages/quickstart.md`. Seed one recipient with two deferrals followed by delivery, a second message without facts and a retained configuration. Use the existing stream mock for two new events.

## Phase 2: Foundational prerequisites

- [x] T002 Freeze current access, response shape and legacy behavior in `crates/iris-api/tests/contract/investigation.rs` using the isolated fixture. Verify allowed and denied roles before adding new behavior.
- [x] T003 Add a reusable fixture for the two workflows to `frontend/e2e/admin-unify-messages.spec.ts`, including a missing target and an unauthorized caller. Verify the fixture cannot touch live mail.

## Phase 3: User Story 1 — Find messages or watch events (P1)

**Goal** — Provide Search and Live events in Messages. Keep individual attempts separate from grouped messages. Preserve paging, saved filters, exports, pause, unseen count and reconnect behavior.

**Independent test** — Search for a recipient with three attempts. Switch to Live events, pause during two arrivals, resume and return to Search. Verify the grouped row, event rows and original filters. One grouped message remains distinct from three recorded attempts and two paused arrivals are counted once.

### Tests first

- [x] T004 [P] [US1] Write the failing unit cases for `MessageView.mode` from [data-model.md](data-model.md) in `frontend/tests/unify-messages.spec.ts`, including missing and invalid values.
- [x] T005 [P] [US1] Reproduce the independent test above in `frontend/e2e/admin-unify-messages.spec.ts`. Assert the observable result and absence of unintended changes.
- [x] T006 [P] [US1] Exercise the access boundary with real storage in `crates/iris-api/tests/contract/investigation.rs`. Verify the authorized baseline, denied scope and incomplete fixture. Confirm the new workflow fails before implementation.

### Implementation

- [x] T007 [US1] Define shared search criteria and identifier resolution using the existing message and observe services in `frontend/src/services/investigation.ts`. Follow [data-model.md](data-model.md) for `MessageView.mode`.
- [x] T008 [US1] Bind grouped results, search, pagination and return state to the shared tabs in `frontend/src/pages/operations/Messages.vue`. Follow [data-model.md](data-model.md) for `MessageView.mode`.
- [x] T009 [US1] Retain pause and filtering, close inactive streams, preserve raw event evidence and expose the direct investigation action in `frontend/src/pages/operations/MailLogs.vue`. Follow [data-model.md](data-model.md) for `MessageView.mode`.

**Checkpoint** — FR-001 and FR-002 pass SC-001 in isolation. Carry recipient and compatible time boundaries between tabs. Retain view-specific filters separately and show any unsupported filter. Keep at most one live subscription.

## Phase 4: User Story 2 — Investigate from either list (P2)

**Goal** — Expose a direct Investigate action in both views. Share overview, timeline, submission, routing, authentication, SMTP replies and raw evidence where recorded. Preserve quick inspection and copy actions.

**Independent test** — Open the same fixture from both lists. Compare its timeline and version, then go Back. Repeat with recording disabled and a deleted rule. Both entry points reach the same investigation in one action with zero secondary searches.

### Tests first

- [x] T010 [P] [US2] Write the failing unit cases for `Evidence.messageId` from [data-model.md](data-model.md) in `frontend/tests/unify-messages.spec.ts`, including missing and invalid values.
- [x] T011 [P] [US2] Reproduce the independent test above in `frontend/e2e/admin-unify-messages.spec.ts`. Assert the observable result and absence of unintended changes.
- [x] T012 [P] [US2] Exercise the access boundary with real storage in `crates/iris-api/tests/contract/investigation.rs`. Verify repeat, failure and stale evidence cases. Confirm the new workflow fails before implementation.

### Implementation

- [x] T013 [US2] Share timeline and evidence sections with the compact view and handle incomplete recording in `frontend/src/components/MessageTimeline.vue`. Follow [data-model.md](data-model.md) for `Evidence.messageId`.
- [x] T014 [US2] Render authorized entity links and restore the correct list, focus and historical version in `frontend/src/pages/operations/Investigation.vue`. Follow [data-model.md](data-model.md) for `Evidence.messageId`.

**Checkpoint** — FR-003 and FR-004 pass SC-002 in isolation. Link the recorded rule, VMTA, source, queue, suppression and retained configuration version with permission checks. Return to the original results, including the selected row.

## Phase 5: Polish and cross-cutting checks

- [x] T015 Exercise FR-005 and FR-006 against `frontend/e2e/admin-unify-messages.spec.ts` including denied access, stale state, redaction and audit. An event without a usable message identifier still opens raw details. A missing historical fact stays unknown. Changing tabs during a late response must never replace a newer selection.
- [x] T016 Verify route and typed consumer compatibility in `frontend/src/router/index.ts`. Keep one live subscription per open list. Never push raw SMTP data into history or retain it after logout.
- [x] T017 Run `specs/044-unify-messages/quickstart.md`, formatting, Clippy, policy byte comparison and per-crate coverage. Document the workflow and rollback in `docs/release-notes.md` and record evidence for SC-001–003.

## Dependencies & Execution Order

Use 043 navigation and existing 041 investigations. Complete T001–T003 first. T004–T006 must establish the first red tests before T007–T009. Then T010–T012 precede T013–T014. Finish with T015–T017.

## Parallel examples

- US1 — T004 and T005 can build independent fixtures in separate files alongside T006.
- US2 — T010 and T011 can run alongside T012 with independent test data.

## Implementation strategy

Deliver **Find messages or watch events** as the first reviewable increment. Preserve the existing path through release checks. Add **Investigate from either list** using the same contracts, then repeat both independent tests. Complete all safety checks before enabling the combined workflow.
