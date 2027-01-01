# Tasks: Sending domain management

[Spec](spec.md) · [Plan](plan.md) · [Contract](contracts/interface.md) · [Field definitions](data-model.md) · [Validation](quickstart.md)

## Phase 1: Setup

- [x] T001 Confirm the baseline and record fixture identifiers in `specs/045-manage-sending-domains/quickstart.md`. Seed one partial setup, one key-only domain, two selectors on one active domain and DMARC reports for two domains. Give a second operator report access only.

## Phase 2: Foundational prerequisites

- [x] T002 Freeze current access, response shape and legacy behavior in `crates/iris-api/tests/contract/onboarding.rs` using the isolated fixture. Verify allowed and denied roles before adding new behavior.
- [x] T003 Add a reusable fixture for the two workflows to `frontend/e2e/admin-manage-sending-domains.spec.ts`, including a missing target and an unauthorized caller. Verify the fixture cannot touch live mail.

## Phase 3: User Story 1 — Find and resume a domain (P1)

**Goal** — Combine setup records, DKIM entries and monitored domains into one searchable list. Include unfinished, existing and key-only domains. Show setup progress separately from health and activation.

**Independent test** — Open a mixed inventory, enter an existing domain with a case variation, resume setup and reload. Confirm the same progress, keys and activation state. Each distinct domain appears exactly once and resuming setup creates zero extra keys or routes.

### Tests first

- [x] T004 [P] [US1] Write the failing unit cases for `Domain.name` from [data-model.md](data-model.md) in `frontend/tests/manage-sending-domains.spec.ts`, including missing and invalid values.
- [x] T005 [P] [US1] Reproduce the independent test above in `frontend/e2e/admin-manage-sending-domains.spec.ts`. Assert the observable result and absence of unintended changes.
- [x] T006 [P] [US1] Exercise the access boundary with real storage in `crates/iris-api/tests/contract/onboarding.rs`. Verify the authorized baseline, denied scope and incomplete fixture. Confirm the new workflow fails before implementation.

### Implementation

- [x] T007 [US1] Normalize authorized onboarding, health and DKIM sources, represent partial errors and page through inventory in `frontend/src/services/domainInventory.ts`. Follow [data-model.md](data-model.md) for `Domain.name`.
- [x] T008 [US1] Expose one inventory with progress and an Add or Resume action that reuses the setup handler in `frontend/src/pages/domain-safety/Onboardings.vue`. Follow [data-model.md](data-model.md) for `Domain.name`.
- [x] T009 [US1] Keep wizard actions, direct links and activation confirmations within the selected domain in `frontend/src/pages/domain-safety/Onboarding.vue`. Follow [data-model.md](data-model.md) for `Domain.name`.

**Checkpoint** — FR-001 and FR-002 pass SC-001 in isolation. Make Add domain start or resume the existing twelve-step wizard. Preserve manual DKIM creation, all setup checks, abandon and explicit activation.

## Phase 4: User Story 2 — Maintain a selected domain (P2)

**Goal** — Keep the selected domain across health, DNS, DKIM rotation and history, routing, DMARC reports and setup. Show last check, selector and pending changes.

**Independent test** — Select one of two domains, inspect its selector, route and report, rotate a test key through existing safeguards and run a check on an unregistered domain. All six sections retain the same domain and an ad hoc check creates zero domain records.

### Tests first

- [x] T010 [P] [US2] Write the failing unit cases for `DomainSection.scope` from [data-model.md](data-model.md) in `frontend/tests/manage-sending-domains.spec.ts`, including missing and invalid values.
- [x] T011 [P] [US2] Reproduce the independent test above in `frontend/e2e/admin-manage-sending-domains.spec.ts`. Assert the observable result and absence of unintended changes.
- [x] T012 [P] [US2] Exercise the access boundary with real storage in `crates/iris-api/tests/contract/onboarding.rs`. Verify repeat, failure and stale evidence cases. Confirm the new workflow fails before implementation.

### Implementation

- [x] T013 [US2] Compose key rotation, history and scoped routing and report links with per-section access checks in `frontend/src/pages/domain-safety/DomainHealth.vue`. Follow [data-model.md](data-model.md) for `DomainSection.scope`.
- [x] T014 [US2] Prefill selected domain and selector, keep standalone checks and isolate periodic from current results in `frontend/src/pages/domain-safety/DomainCheck.vue`. Follow [data-model.md](data-model.md) for `DomainSection.scope`.

**Checkpoint** — FR-003 and FR-004 pass SC-002 in isolation. Retain manual DNS checks for arbitrary domains without registration. Distinguish a live check from periodic evidence, enforce separate report and routing permissions, and direct global return address edits to global settings.

## Phase 5: Polish and cross-cutting checks

- [x] T015 Exercise FR-005 and FR-006 against `frontend/e2e/admin-manage-sending-domains.spec.ts` including denied access, stale state, redaction and audit. Report data may be unavailable to a DKIM operator. A reports-only user retains the all-domain report list. Partial loading must show an unavailable source instead of suggesting a missing key.
- [x] T016 Verify route and typed consumer compatibility in `frontend/src/router/index.ts`. Keep section failures local. Test a domain beyond the first inventory page and do not request unauthorized sources.
- [x] T017 Run `specs/045-manage-sending-domains/quickstart.md`, formatting, Clippy, policy byte comparison and per-crate coverage. Document the workflow and rollback in `docs/release-notes.md` and record evidence for SC-001–003.

## Dependencies & Execution Order

Use 043 navigation and 038 domain setup. Complete T001–T003 first. T004–T006 must establish the first red tests before T007–T009. Then T010–T012 precede T013–T014. Finish with T015–T017.

## Parallel examples

- US1 — T004 and T005 can build independent fixtures in separate files alongside T006.
- US2 — T010 and T011 can run alongside T012 with independent test data.

## Implementation strategy

Deliver **Find and resume a domain** as the first reviewable increment. Preserve the existing path through release checks. Add **Maintain a selected domain** using the same contracts, then repeat both independent tests. Complete all safety checks before enabling the combined workflow.
