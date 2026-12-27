# Tasks — Close admin console gaps

Use [spec](spec.md), [plan](plan.md), [contracts](contracts/admin.md), [model](data-model.md) and [validation guide](quickstart.md). Paths start at the repository root. [P] marks independent work within a phase after prerequisites. Confirm each new test fails for the expected reason before its implementation. Run it again before refactoring.

## Phase 1 — Setup

- [X] T001 Record baseline test counts, coverage and reachable test dependencies in specs/020-close-admin-gaps/quickstart.md using .github/workflows/ci.yml.
- [X] T002 Map every operation in contracts/admin.md to a typed fixture entry in frontend/tests/fixtures/admin-contract.json with method, path, authority, required inputs and response including nullability.

## Phase 2 — Foundations

- [X] T003 [P] Register admin contract tests in crates/iris-api/tests/contract.rs and add failing schema, denial and redaction cases in crates/iris-api/tests/contract/admin_parity.rs using T002.
- [X] T004 [P] Add failing tests for confirmation, cancellation, duplicate submit, stale success/error and 204 handling in frontend/tests/admin-actions.spec.ts.
- [X] T005 Implement reusable authorization and audit assertion helpers in crates/iris-api/tests/support.rs and served-schema comparison in crates/iris-api/tests/contract/admin_parity.rs. Enable each operation's assertions as its story lands.
- [X] T006 Implement confirmation, pending state, abortable reads and stale-result guards in frontend/src/components/ConfirmAction.vue, frontend/src/services/http.ts and frontend/src/composables/useLatestRequest.ts per data-model.md Action.target and View.generation.
- [X] T007 Extract action rendering from frontend/src/pages/outbound/CrudList.vue into frontend/src/components/ResourceActions.vue with typed row and collection actions, permission gates and explicit success/error handling. Keep existing verify actions green.

## Phase 3 — US1 Manage access and credentials (P1, MVP)

Goal FR-001–003 and FR-007. Independently verify fresh login, permissions, revocation and unchanged MFA with disposable accounts.

- [X] T008 [P] [US1] Test user create, password change/reset, unknown roles, last owner, rotations, toggles, delete, 204, denial and audit secrecy in crates/iris-api/tests/contract/admin_access.rs and register in crates/iris-api/tests/contract.rs.
- [X] T009 [P] [US1] Test password boundaries and safe role replacement in crates/iris-auth/src/usecase.rs and crates/iris-db/tests/admin_access.rs.
- [X] T010 [P] [US1] Cover blank credentials, optional edit secrets, denied controls, self-service errors and fresh-session outcomes in frontend/tests/admin-access.spec.ts and frontend/e2e/admin-parity.spec.ts.
- [X] T011 [US1] Share validation in crates/iris-auth/src/usecase.rs and crates/iris-auth/src/lib.rs, apply it in crates/iris-api/src/handlers/users.rs and reject unknown role assignments before mutation in crates/iris-db/src/repo/user.rs per data-model.md Access.new_password and Access.roles.
- [X] T012 [US1] Validate creation and rotation in crates/iris-api/src/handlers/injection.rs and crates/iris-api/src/handlers/monitoring.rs per data-model.md Credential.password. Verify encrypted persistence, sanitized errors and audit events.
- [X] T013 [US1] Document US1 request/response types and register paths in crates/iris-api/src/routes.rs and crates/iris-api/src/handlers/auth.rs plus the handlers from T011–T012. Enable US1 contract assertions.
- [X] T014 [US1] Add typed change, reset, rotate, enable and delete calls to frontend/src/services/admin.ts. Add personal change to frontend/src/pages/security/Mfa.vue and role replacement/reset to frontend/src/pages/security/Users.vue per data-model.md Access.new_password and Access.roles. Handle wrong current password inline and refresh own permissions via login.
- [X] T015 [US1] Add creation validation and rotation dialogs for both credential types plus injection enable, disable and delete in frontend/src/pages/outbound/resources.ts and frontend/src/components/CredentialActions.vue. Connect frontend/src/components/ResourceActions.vue per data-model.md Credential.password and Action.target.

## Phase 4 — US2 Complete search and pagination (P1)

Goal FR-004–005. Each list must independently pass the 125-row exercise, including delayed navigation and accurate filtered counts.

- [X] T016 [P] [US2] Seed all nine lists and test literal wildcards, tied times, role joins, probe reason, report children, account and bounce filters in crates/iris-db/tests/admin_search.rs with real storage.
- [X] T017 [P] [US2] Add HTTP cases for defaults, search, bounds, permissions and totals in crates/iris-api/tests/contract/admin_search.rs and register in crates/iris-api/tests/contract.rs.
- [X] T018 [P] [US2] Test reversed completions, stale options, page correction, search reset, unpaged filtering and audit detail in frontend/tests/admin-lists.spec.ts and frontend/e2e/admin-lists.spec.ts.
- [X] T019 [US2] Define typed search criteria and compatible list methods in crates/iris-core/src/model.rs, crates/iris-core/src/repo.rs and crates/iris-core/src/probe.rs per data-model.md Search.q, Search.page, Search.page_size and Page.total.
- [X] T020 [P] [US2] Implement matching bound count/page predicates and stable ordering for roles, users, audit and worker errors in crates/iris-db/src/repo/user.rs, crates/iris-db/src/repo/audit.rs and crates/iris-db/src/repo/worker_error.rs per data-model.md Search.q and Page.total.
- [X] T021 [P] [US2] Apply the same query rules to bounces, DSN, feedback and DMARC in crates/iris-db/src/repo/mail.rs and crates/iris-db/src/repo/deliverability.rs per data-model.md Search.q and Page.total. Page reports before loading child rows.
- [X] T022 [P] [US2] Implement filtered probes and Rspamd counts and rows in crates/iris-db/src/repo/monitoring.rs and crates/iris-db/src/repo/inbound.rs per data-model.md Search.q and Page.total. Keep latest reason consistent with display.
- [X] T023 [US2] Wire q and paging through crates/iris-api/src/handlers/{users,audit,observe,deliverability,inbound,monitoring}.rs, sanitize audit detail, publish schemas in crates/iris-api/src/routes.rs and enable US2 contract checks.
- [X] T024 [US2] Add typed page loading and debounced search in frontend/src/composables/usePagedList.ts and frontend/src/services/outbound.ts per data-model.md Search.q, Search.page, Search.page_size, Page.total and View.generation. Reuse frontend/src/components/Pager.vue.
- [X] T025 [P] [US2] Mark the six paged resources in frontend/src/pages/outbound/resources.ts and integrate T024 in frontend/src/pages/outbound/CrudList.vue. Clear old rows, options and action state on navigation. Guard reads and mutation callbacks per data-model.md View.generation.
- [X] T026 [P] [US2] Wire T024 into frontend/src/services/admin.ts, frontend/src/services/observe.ts, frontend/src/pages/security/Users.vue, frontend/src/pages/security/Audit.vue and frontend/src/pages/operations/Workers.vue. Display safe audit evidence and preserve refresh behavior.

## Phase 5 — US3 Complete configuration actions (P1)

Goal FR-006–007. Verify repeated seed, both DKIM states, cancelled and completed deletes, processor conflict and unchanged active policy.

- [X] T027 [P] [US3] Test permissions, audit, duplicate seeds, response statuses and missing targets in crates/iris-api/tests/contract/admin_config.rs and register in crates/iris-api/tests/contract.rs.
- [X] T028 [P] [US3] Test action visibility, confirmation identity, conflict messaging and preview versus active state in frontend/tests/config-actions.spec.ts and frontend/e2e/admin-config.spec.ts.
- [X] T029 [US3] Complete audit coverage and typed operation schemas in crates/iris-api/src/handlers/{deliverability,outbound,inbound,operations}.rs and crates/iris-api/src/routes.rs. Enable US3 contract assertions.
- [X] T030 [US3] Implement DKIM PATCH, seed count and processor test calls in frontend/src/services/outbound.ts. Wire them and the three DELETE actions in frontend/src/pages/outbound/resources.ts and frontend/src/components/ResourceActions.vue per data-model.md Action.target. Explain pending policy changes and refresh after success or missing target.

## Phase 6 — US4 Evidence and system monitoring (P2)

Goal FR-008–009. Inspect a multi-source report, switch probes during loading and verify persisted settings plus all four test outcomes independently.

- [X] T031 [P] [US4] Test monitor round-trip, invalid thresholds, audit, simulated and failed sends, nullable raw text, events and global counts in crates/iris-api/tests/contract/admin_monitor.rs and register in crates/iris-api/tests/contract.rs.
- [X] T032 [P] [US4] Add markup, stale selection, empty evidence, permissions and test confirmation cases in frontend/tests/monitor-evidence.spec.ts and frontend/e2e/admin-monitor.spec.ts.
- [X] T033 [US4] Implement monitor validation and missing audit records in crates/iris-api/src/handlers/operations.rs and crates/iris-api/src/handlers/notifications.rs per data-model.md Monitor.thresholds and Monitor.notify_email. Document monitor and evidence schemas in crates/iris-api/src/routes.rs and enable US4 assertions.
- [X] T034 [P] [US4] Add typed probe and DMARC reads in frontend/src/services/evidence.ts. Wire frontend/src/components/ReportEvidence.vue into frontend/src/pages/outbound/CrudList.vue per data-model.md Evidence.selection and View.generation. Render escaped probe text, events, global domain counts and all report records.
- [X] T035 [P] [US4] Add typed settings and test calls in frontend/src/services/systemMonitor.ts and integrate frontend/src/components/SystemMonitor.vue into frontend/src/pages/operations/Operations.vue per data-model.md Monitor.thresholds, Monitor.notify_email and Action.target. Separate save from confirmed channel tests.

## Phase 7 — US5 Trust live mail status (P2)

Goal FR-003 and FR-010. Disconnect a stream and verify one recovering subscription, matching missed records and zero retries after stop.

- [X] T036 [P] [US5] Test missing session, denied mail permission, allowed subscription and event delivery in crates/iris-api/tests/contract/mail_stream.rs and register in crates/iris-api/tests/contract.rs.
- [X] T037 [P] [US5] Add fake-clock tests for EOF, invalid responses, retries, stable reset, auth failures, coalescing and teardown in frontend/tests/observe.spec.ts and recovery checks in frontend/e2e/admin-stream.spec.ts.
- [X] T038 [US5] Check publishers in crates/iris-api/src/state.rs and bin/iris/src/workers.rs. Enforce mail read access before exposing mail events, document stream responses and enable US5 checks in crates/iris-api/src/routes.rs.
- [X] T039 [US5] Implement cancellable authenticated stream handling in frontend/src/services/observe.ts per data-model.md Stream.state and Stream.delay. Distinguish intentional aborts and check HTTP status and content type.
- [X] T040 [US5] Show actual connection state in frontend/src/pages/operations/MailLogs.vue, reload on recovery and coalesce refresh hints while protecting current filters per data-model.md View.generation.

## Phase 8 — Cross-cutting verification

- [X] T041 [P] Add negative fixture tests for missing actions, method changes, required fields, response types and page totals in frontend/tests/admin-contract.spec.ts and crates/iris-api/tests/contract/admin_parity.rs for FR-011.
- [X] T042 [P] Verify authenticated browser fixtures use disposable identities, simulated sends and isolated records in frontend/e2e/admin-parity.spec.ts and frontend/playwright.config.ts. Disable sensitive traces for credential flows.
- [X] T043 Compare actual service calls and rendered action coverage to T002 in frontend/tests/descriptor-drift.spec.ts and frontend/tests/admin-contract.spec.ts. Connect served schema comparison, storage checks and isolated browser runs in .github/workflows/ci.yml. Fail on missing operations or skipped required suites.
- [X] T044 Run specs/020-close-admin-gaps/quickstart.md across all admin browser suites. Record query plans, coverage, audit and security review results there. Update docs/authorization.md and docs/release-notes.md with permissions, validation changes, rollout and rollback.

## Dependencies & Execution Order

T001 → T002 → T003/T004 → T005–T007. Start each story with its red tests. Finish the story's contract checks and independent test before declaring it complete. US1, US2, US3 and US5 can start after foundations. US4 integrates after US2 for paged evidence. Serialize edits to shared routes, test registration, descriptor and service files. All stories precede T041–T044.

## Parallel examples

| Story | Independent work |
| --- | --- |
| US1 | T008, T009 and T010 |
| US2 | T016–T018, then T020–T022 after T019, then T025 and T026 after T024 |
| US3 | T027 and T028 |
| US4 | T031 and T032, then T034 and T035 after T033 |
| US5 | T036 and T037 |

## Implementation Strategy

Ship the foundations and US1 as the MVP after its focused checks. Follow with US2 and US3, then US4 and US5. Run the full release gates after integration. Deploy server changes ahead of dependent clients.
