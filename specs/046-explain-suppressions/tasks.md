# Tasks: Bounce classification and suppression decisions

[Spec](spec.md) · [Plan](plan.md) · [Contract](contracts/interface.md) · [Field definitions](data-model.md) · [Validation](quickstart.md)

## Phase 1: Setup

- [x] T001 Confirm the baseline and record fixture identifiers in `specs/046-explain-suppressions/quickstart.md`. Use synthetic 452 mailbox full, 550 unknown recipient and sender-policy replies. Supply two recorded answers where a draft pattern changes only one. Include a mail-only and a suppression-only operator.

## Phase 2: Foundational prerequisites

- [x] T002 Freeze current access, response shape and legacy behavior in `crates/iris-api/tests/contract/bounce_rules.rs` using the isolated fixture. Verify allowed and denied roles before adding new behavior.
- [x] T003 Add a reusable fixture for the two workflows to `frontend/e2e/admin-explain-suppressions.spec.ts`, including a missing target and an unauthorized caller. Verify the fixture cannot touch live mail.

## Phase 3: User Story 1 — Explain a refusal once (P1)

**Goal** — Group Bounces, Suppressed addresses, Classification rules, Suppression policy and DSN reports. Provide one SMTP reply tester accessible from a bounce, rule or cause and prefill only the selected reply.

**Independent test** — Try mailbox full, invalid mailbox and blocked sender examples from all three entry points. Compare outcomes under the same settings, then check counts and audit history. All nine runs agree by input and create zero suppressions, delivery attempts or counter changes.

### Tests first

- [x] T004 [P] [US1] Write the failing unit cases for `Reply.decision` from [data-model.md](data-model.md) in `frontend/tests/explain-suppressions.spec.ts`, including missing and invalid values.
- [x] T005 [P] [US1] Reproduce the independent test above in `frontend/e2e/admin-explain-suppressions.spec.ts`. Assert the observable result and absence of unintended changes.
- [x] T006 [P] [US1] Exercise the access boundary with real storage in `crates/iris-api/tests/contract/bounce_rules.rs`. Verify the authorized baseline, denied scope and incomplete fixture. Confirm the new workflow fails before implementation.

### Implementation

- [x] T007 [US1] Map rule, assigned cause, thresholds and unknown evidence from the server result and current policy in `frontend/src/services/bounceRules.ts`. Follow [data-model.md](data-model.md) for `Reply.decision`.
- [x] T008 [US1] Replace both Try an answer forms with one accessible read-only tester and clear transient replies on exit in `frontend/src/components/BounceTester.vue`. Follow [data-model.md](data-model.md) for `Reply.decision`.
- [x] T009 [US1] Wire the bounce row action and five existing pages, respecting mail and suppression read permissions separately in `frontend/src/pages/outbound/CrudList.vue`. Follow [data-model.md](data-model.md) for `Reply.decision`.

**Checkpoint** — FR-001 and FR-002 pass SC-001 in isolation. Explain the matching custom or built-in rule, cause, threshold, duration, count or action and reason. Distinguish watch, current cause policy and legacy fallback. A test must leave stored evidence and counters unchanged.

## Phase 4: User Story 2 — Review a recipient decision (P2)

**Goal** — Link the address to its recorded suppression and decision history. Separate the original evidence from a current simulation, including unknown and expired evidence.

**Independent test** — Change a test rule, preview two known responses and cancel. Check historical decisions and an affected recipient. Verify a read-only user cannot change policy. The two-response fixture shows one changed classification and one unchanged result, with zero changes on cancel.

### Tests first

- [x] T010 [P] [US2] Write the failing unit cases for `Preview.sample` from [data-model.md](data-model.md) in `frontend/tests/explain-suppressions.spec.ts`, including missing and invalid values.
- [x] T011 [P] [US2] Reproduce the independent test above in `frontend/e2e/admin-explain-suppressions.spec.ts`. Assert the observable result and absence of unintended changes.
- [x] T012 [P] [US2] Exercise the access boundary with real storage in `crates/iris-api/tests/contract/bounce_rules.rs`. Verify repeat, failure and stale evidence cases. Confirm the new workflow fails before implementation.

### Implementation

- [x] T013 [US2] Implement bounded draft comparison using iris-core cause and rule logic, register in crates/iris-api/src/routes.rs and document the contract in `crates/iris-api/src/handlers/bounce_rules.rs`. Follow [data-model.md](data-model.md) for `Preview.sample`.
- [x] T014 [US2] Present comparison before save and link recorded decisions to frontend/src/pages/domain-safety/Suppressions.vue without modifying history in `frontend/src/pages/operations/BounceRules.vue`. Follow [data-model.md](data-model.md) for `Preview.sample`.

**Checkpoint** — FR-003 and FR-004 pass SC-002 in isolation. Preserve rule order, cause editing, lookup, import, export and confirmed removal. Show an unsaved rule preview against a bounded sample of recorded responses with changed and unchanged counts. Apply nothing until saved.

## Phase 5: Polish and cross-cutting checks

- [x] T015 Exercise FR-005 and FR-006 against `frontend/e2e/admin-explain-suppressions.spec.ts` including denied access, stale state, redaction and audit. An absent threshold, incomplete address history or unavailable cause is shown explicitly. Sender or infrastructure faults must retain existing recipient protection. Test input stays out of URLs and logs.
- [x] T016 Verify route registration, typed errors, OpenAPI and client parity against `crates/iris-api/src/lib.rs`. Bound previews to 100 records. A preview uses the same classifier with an in-memory draft. No per-recipient suppression mutation or persisted draft.
- [x] T017 Run `specs/046-explain-suppressions/quickstart.md`, formatting, Clippy, policy byte comparison and per-crate coverage. Document the workflow and rollback in `docs/release-notes.md` and record evidence for SC-001–003.

## Dependencies & Execution Order

Use 043 navigation and 037 suppression causes. Complete T001–T003 first. T004–T006 must establish the first red tests before T007–T009. Then T010–T012 precede T013–T014. Finish with T015–T017.

## Parallel examples

- US1 — T004 and T005 can build independent fixtures in separate files alongside T006.
- US2 — T010 and T011 can run alongside T012 with independent test data.

## Implementation strategy

Deliver **Explain a refusal once** as the first reviewable increment. Preserve the existing path through release checks. Add **Review a recipient decision** using the same contracts, then repeat both independent tests. Complete all safety checks before enabling the combined workflow.
