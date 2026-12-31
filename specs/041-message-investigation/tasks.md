# Tasks: Advanced Message Investigation

**Input**: [spec.md](spec.md), [plan.md](plan.md), [research.md](research.md), [data-model.md](data-model.md), [contracts/investigation-api.md](contracts/investigation-api.md), [quickstart.md](quickstart.md)

Tests come before the code they test (constitution III). `[P]` = can run beside its neighbours: other files, no open dependency.

## Phase 1: Setup and open questions

- [x] T001 Work on branch `041-message-investigation`; commit nothing to `master`
- [x] T002 Settle research R1/R2 on the trial stack with real KumoMTA: capture one `Reception`, `TransientFailure`, `Delivery` and `Bounce` record and write into `specs/041-message-investigation/research.md` whether each carries `meta`, `peer_address`, `created`, `source_address` (with and without proxy) and `nodeid`
- [x] T003 [P] Settle research R4 and R5 the same way: what the SMTP answer and the injection answer return for a submission with three recipients, whether a batch identifier exists, and how injected mail reaches KumoMTA; write the findings and the decision (siblings kept or user story 4 dropped; credential name available or not) into `specs/041-message-investigation/research.md`

## Phase 2: Foundational (blocks all stories)

- [x] T004 Migration `crates/iris-db/migrations/0047_message_investigation.sql` per data-model.md: columns `mail_records.submitted_via`, `mail_records.submitted_by`, `mail_records.client_address`, `mail_records.submitted_at`, `mail_records.vmta_group`, `mail_records.source_address`, `mail_records.dkim_identity`, `mail_records.config_version`, `mail_records.response_code` with their checks and partial indexes; table `node_config_versions` (`node_config_versions.node`, `node_config_versions.version`, `node_config_versions.applied_at`); column `global_settings.record_message_facts`
- [x] T005 [P] Tests then code: global setting `record_message_facts` (data-model.md `global_settings.record_message_facts`) in `crates/iris-core/src/entity.rs`, `crates/iris-db/src/repo/operations.rs`, `crates/iris-api/src/handlers/operations.rs` (`applies: "apply"`, older clients keep the value), contract test in `crates/iris-api/tests/contract/settings.rs`
- [x] T006 Tests then code: snapshot field for the switch and `needed_format()` returning 7 only when it is on, in `crates/iris-core/src/snapshot.rs`, `crates/iris-core/src/config_history.rs`, `crates/iris-db/src/repo/config_catalog.rs`, `crates/iris-policy/src/apply.rs`
- [x] T007 Tests then code in `crates/iris-policy/tests/message_facts.rs` and new include `crates/iris-policy/src/templates/facts.lua.jinja`: with the switch on the policy sets `iris_via`, `iris_auth`, `iris_group` and `iris_dkim` and lists them in `log_parameters.meta`; lint gate passes; no secret value is ever set as meta; with the switch off the render is byte-identical (extend `crates/iris-policy/tests/golden.rs` and `determinism.rs`)
- [x] T008 [P] Tests then code: `MessageFacts` and its reading from a log record in new `crates/iris-core/src/message_facts.rs` and `crates/iris-core/src/logrecord.rs`: meta and record fields to the fields of data-model.md (`mail_records.submitted_via` … `mail_records.response_code`), lengths cut, addresses validated, response code parsed from the answer, missing values stay unknown
- [x] T009 Tests then code (PG): the row of a message gets its facts from the first stored record and `mail_records.source_address` / `mail_records.response_code` from the last attempt, in `crates/iris-core/src/repo.rs` (`NewMailRecord`) and `crates/iris-db/src/repo/ingest.rs`; records without facts change nothing
- [x] T010 (changed: no table, version by time; research.md Outcome R3) Tests then code (PG): `node_config_versions` repository in new `crates/iris-db/src/repo/node_config.rs`, written when a node has applied a version (`crates/iris-policy/src/apply.rs` and the reconcile worker), read by the log worker through a refreshed in-memory copy to set `mail_records.config_version` from `(node, submitted_at)`; pruned with mail retention in `crates/iris-db/src/repo/retention.rs`

## Phase 3: User Story 1 — one page tells what happened (P1) 🎯 MVP

- [x] T011 [P] [US1] Table-driven tests then code: `investigation(row, events, configuration) -> Investigation` in new `crates/iris-core/src/investigation.rs` covering acceptance scenarios 1 to 7 (SMTP login, injection, rule matched, no rule and default route, deferred twice then delivered, still waiting, signed and not signed) and the edge cases inbound mail, setup test, attempts not recorded
- [x] T012 [US1] Contract test then code: `GET /api/v1/messages/:id/investigation` per contracts/investigation-api.md in new `crates/iris-api/src/handlers/investigation.rs`, route in `crates/iris-api/src/lib.rs`, OpenAPI in `crates/iris-api/src/routes.rs`; `mail:read`; 404 for an unknown id; no secret or content in the answer
- [x] T013 [P] [US1] Frontend service `frontend/src/services/investigation.ts` and tests
- [x] T014 [US1] Tests then code: page `frontend/src/pages/operations/Investigation.vue` with `frontend/src/components/investigation/SubmissionPart.vue`, `RoutingPart.vue`, `AuthenticationPart.vue`, `DeliveryPart.vue`; route `/operations/messages/:id`; "not recorded", "not finished" and "attempts were not recorded" states; usable on a narrow screen
- [x] T015 [US1] Tests then code: rows of Mail Logs, Message Search results and message links in suppression and bounce evidence open the investigation page (`frontend/src/pages/operations/Messages.vue`, the Mail Logs page, `frontend/src/components/ReportEvidence.vue`); the old timeline view is replaced
- [x] T016 [US1] The switch in `frontend/src/pages/operations/Operations.vue` with a hint that Apply config restarts KumoMTA, and the page's notice when recording is off (FR-007a)

## Phase 4: User Story 2 — the past, not the present (P1)

- [x] T017 [US2] Tests then code in `crates/iris-core/src/investigation.rs`: recorded names are never replaced by current ones; each gets `exists` and "changed since"; a pruned configuration version stays a number without a link; a message from before recording shows every part as not recorded (acceptance scenarios 1 to 4)
- [x] T018 [US2] Contract test in `crates/iris-api/tests/contract/investigation.rs`: record a message, rename the rule, change the group and the VMTA address, apply; the first message's answer is unchanged except for the `exists` and version marks, and a second message shows the new values
- [x] T019 [P] [US2] Page tests: the marks "no longer exists" and "configuration changed since", and links offered only with the permission of their page (FR-013, FR-021)

## Phase 5: User Story 3 — find messages by what you know (P2)

- [x] T020 [US3] Tests then code: new filters on `MessageQuery` in `crates/iris-core/src/message_event.rs` (validation in `checked()`: `response_code` as code or class, `attempts_min`/`attempts_max`, addresses, lengths) and their SQL in `crates/iris-db/src/repo/messages.rs`, each alone and combined (acceptance scenarios 1 to 6); measure each filter over a week of trial mail and write the timings into research.md R8
- [x] T021 [US3] Contract test then code: query parameters and `meta.facts_since` on `GET /api/v1/messages`, and `GET /api/v1/messages/filters`, per contracts/investigation-api.md, in `crates/iris-api/src/handlers/messages.rs`
- [x] T022 [US3] Tests then code: filter form in `frontend/src/pages/operations/Messages.vue` (choosing filters filled from `/messages/filters`, text filters, attempts as at least / at most), filters kept in the page address (FR-020), the "facts exist since" notice, empty result shows the applied filters

## Phase 6: User Story 4 — a submission and its messages (P3)

- [x] T023 (story dropped; spec.md "As built") [US4] Only if T003 kept it: tests then code for siblings in `crates/iris-db/src/repo/messages.rs` and `crates/iris-core/src/investigation.rs`, and their list on the page; otherwise mark this story as dropped in `specs/041-message-investigation/spec.md` with the reason

## Phase 7: Polish

- [x] T024 (run as a scripted trial against real KumoMTA, 41 checks; not added to `tests/e2e-behavior`) [P] Live scenario `message-investigation` in `tests/e2e-behavior` following quickstart.md steps 1 to 6 against real KumoMTA
- [x] T025 [P] Guide `docs/message-investigation.md`, release notes, and a check of SC-005 by searching recorded rows and answers of the trial for the test passwords and keys
- [ ] T026 (not done: no throughput measurement was made) Throughput check for SC-006: the existing ingest throughput test with facts on and off, result in research.md
- [x] T027 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, frontend lint, type check, tests and build; independent code review and its fixes

## Dependencies

- T002 and T003 first: they can change the data model (R2) and the scope (R4, R5).
- Phase 2 blocks everything. T006 before T007; T008 before T009; T009 before T010.
- US1 (T011–T016) is the MVP. US2 builds on T011. US3 needs only Phase 2. US4 needs T003's decision.

## Parallel examples

- After T004: T005 and T008 together.
- In US1: T011 and T013 together, then T012 and T014.

## Implementation strategy

MVP = Phases 1 to 3: the page for one message, with facts recorded from the switch onward. Then US2 (the reason the facts are recorded), US3 (filters), US4 if it survives research.
