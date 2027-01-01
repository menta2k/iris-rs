# Tasks: Task navigation and contextual links

[Spec](spec.md) · [Plan](plan.md) · [Contract](contracts/interface.md) · [Field definitions](data-model.md) · [Validation](quickstart.md)

## Phase 1: Setup

- [x] T001 Confirm the baseline and record fixture identifiers in `specs/043-unify-navigation/quickstart.md`. Use an owner, mail-only, settings-only and signed-in account without resource permissions. Seed a paged result, a removed object, and an incident with a retained version.

## Phase 2: Foundational prerequisites

- [x] T002 Freeze current access, response shape and legacy behavior in `crates/iris-api/tests/contract/admin_access.rs` using the isolated fixture. Verify allowed and denied roles before adding new behavior.
- [x] T003 Add a reusable fixture for the two workflows to `frontend/e2e/admin-unify-navigation.spec.ts`, including a missing target and an unauthorized caller. Verify the fixture cannot touch live mail.

## Phase 3: User Story 1 — Find every existing page (P1)

**Goal** — Group all 49 full-access menu links under the five sections and 24 destinations in the route inventory. Keep each former name searchable and select its corresponding tab.

**Independent test** — Open every old bookmark as an owner, then repeat with restricted roles. Each authorized bookmark opens its original action and denied pages reveal no records. 49 of 49 links resolve and all 24 destinations are reachable by keyboard at 320 and 1440 pixels.

### Tests first

- [x] T004 [P] [US1] Write the failing unit cases for `Destination.access` from [data-model.md](data-model.md) in `frontend/tests/unify-navigation.spec.ts`, including missing and invalid values.
- [x] T005 [P] [US1] Reproduce the independent test above in `frontend/e2e/admin-unify-navigation.spec.ts`. Assert the observable result and absence of unintended changes.
- [x] T006 [P] [US1] Exercise the access boundary with real storage in `crates/iris-api/tests/contract/admin_access.rs`. Verify the authorized baseline, denied scope and incomplete fixture. Confirm the new workflow fails before implementation.

### Implementation

- [x] T007 [US1] Define the typed destination and legacy label registry, with an exhaustive route fixture in `frontend/src/router/navigation.ts`. Follow [data-model.md](data-model.md) for `Destination.access`.
- [x] T008 [US1] Render authorized groups and aliases, mount a shared tab and breadcrumb shell from frontend/src/App.vue and reuse current lazy views in `frontend/src/components/NavSidebar.vue`. Follow [data-model.md](data-model.md) for `Destination.access`.
- [x] T009 [US1] Preserve old links and detail ownership, apply authorization and restore scroll without duplicating history entries in `frontend/src/router/index.ts`. Follow [data-model.md](data-model.md) for `Destination.access`.

**Checkpoint** — FR-001 and FR-002 pass SC-001 in isolation. Preserve existing paths, query parameters, fragments and nested detail links on refresh. Expose only permitted tabs and avoid loading inaccessible or inactive views.

## Phase 4: User Story 2 — Follow an entity and return (P2)

**Goal** — Make a displayed recipient, message, sending IP, VMTA, sending domain, provider, rule, version, queue, incident, suppression cause or node open its precise authorized context when identifiable.

**Independent test** — Follow a filtered incident to its configuration, cancel a dirty exit, then return. Repeat for each entity type with missing and forbidden targets. All 12 entity cases open the intended record or an explicit unavailable state. No repeated search is necessary.

### Tests first

- [x] T010 [P] [US2] Write the failing unit cases for `ReturnContext.target` from [data-model.md](data-model.md) in `frontend/tests/unify-navigation.spec.ts`, including missing and invalid values.
- [x] T011 [P] [US2] Reproduce the independent test above in `frontend/e2e/admin-unify-navigation.spec.ts`. Assert the observable result and absence of unintended changes.
- [x] T012 [P] [US2] Exercise the access boundary with real storage in `crates/iris-api/tests/contract/admin_access.rs`. Verify repeat, failure and stale evidence cases. Confirm the new workflow fails before implementation.

### Implementation

- [x] T013 [US2] Resolve entity links and safe fallback labels, track session-local list state and discard it on auth changes in `frontend/src/router/context.ts`. Follow [data-model.md](data-model.md) for `ReturnContext.target`.
- [x] T014 [US2] Wire all inventory link cases at their source views, including version selection, dirty leave guards and focus restoration in `frontend/src/pages/operations/Investigation.vue`. Follow [data-model.md](data-model.md) for `ReturnContext.target`.

**Checkpoint** — FR-003 and FR-004 pass SC-002 in isolation. Show breadcrumbs, retain compatible filters, page, order, scroll and focus on Back, and protect unsaved edits. Clear transient context on logout or role loss.

## Phase 5: Polish and cross-cutting checks

- [x] T015 Exercise FR-005 and FR-006 against `frontend/e2e/admin-unify-navigation.spec.ts` including denied access, stale state, redaction and audit. A deleted identity, ambiguous historical name or expired version must never open a different current object. A group with zero visible tabs disappears.
- [x] T016 Verify route and typed consumer compatibility in `frontend/src/router/index.ts`. Verify route ownership and permission combinations against [navigation.md](contracts/navigation.md). Avoid fetching every tab to construct counts.
- [ ] T017 Run `specs/043-unify-navigation/quickstart.md`, formatting, Clippy, policy byte comparison and per-crate coverage. Document the workflow and rollback in `docs/release-notes.md` and record evidence for SC-001–003.

## Dependencies & Execution Order

Start here. Keep existing pages working behind the new navigation until each consolidation ships. Complete T001–T003 first. T004–T006 must establish the first red tests before T007–T009. Then T010–T012 precede T013–T014. Finish with T015–T017.

## Parallel examples

- US1 — T004 and T005 can build independent fixtures in separate files alongside T006.
- US2 — T010 and T011 can run alongside T012 with independent test data.

## Implementation strategy

Deliver **Find every existing page** as the first reviewable increment. Preserve the existing path through release checks. Add **Follow an entity and return** using the same contracts, then repeat both independent tests. Complete all safety checks before enabling the combined workflow.
