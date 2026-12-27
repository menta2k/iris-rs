# Tasks: Message timeline

**Input**: [spec](./spec.md), [plan](./plan.md), [data model](./data-model.md), [API](./contracts/messages-api.md)

## Phase 1: Foundation

- [ ] T001 [P] Tests for final and other events, event key and precise time in `crates/iris-core/tests/message_event.rs`
- [ ] T002 Migration with `mail_events` and the changed tables (data-model.md `mail_events.occurred_at`, `mail_events.event_key`, `mail_events.kumo_id`, `mail_events.type`, `mail_events.attempt`, `global_settings.record_message_events`) in `crates/iris-db/migrations/0027_message_events.sql`
- [ ] T003 Event type, key and new record fields in `crates/iris-core/src/{message_event,logrecord,repo}.rs`

## Phase 2: User Story 1 - Find a message (P1)

**Test**: delivery, bounce message and complaint of one message appear in order.

- [ ] T004 [P] [US1] Repository tests: search by each term, letter case, range, paging, timeline order in `crates/iris-db/tests/messages.rs`
- [ ] T005 [P] [US1] Contract tests incl. 400, 403 and 404 in `crates/iris-api/tests/contract/messages.rs`
- [ ] T006 [US1] Repository in `crates/iris-db/src/repo/messages.rs`
- [ ] T007 [US1] Link bounce messages and complaints by verified signature (data-model.md `dsn_messages.message_id`, `feedback_reports.message_id`) in `crates/iris-workers/src/{dsn,fbl}.rs`
- [ ] T008 [US1] Endpoints and OpenAPI in `crates/iris-api/src/handlers/messages.rs`
- [ ] T009 [US1] Search page, timeline component, link from Mail Logs, menu, tests in `frontend/src/pages/operations/Messages.vue`, `frontend/tests/messages.spec.ts`

## Phase 3: User Story 2 - Receptions and retries (P2)

**Test**: reception, two failures and the delivery appear once each.

- [ ] T010 [P] [US2] Tests: golden policy unchanged when off, filter gone when on, for both transports, in `crates/iris-policy/tests/log_transport.rs`
- [ ] T011 [P] [US2] Ingest tests: retry before result, duplicates, requeue does not become the result, in `crates/iris-db/tests/messages.rs` and `crates/iris-workers/tests/log_stream.rs`
- [ ] T012 [US2] Route events in `crates/iris-workers/src/log_stream.rs`
- [ ] T013 [US2] Setting in snapshot, template, settings API and page

## Phase 4: User Story 3 - Cost (P2)

- [ ] T014 [P] [US3] Tests for the estimate and retention of `mail_events` in `crates/iris-db/tests/{messages,retention}.rs`
- [ ] T015 [US3] Measure the size per event; estimate, retention policy (data-model.md `retention_policies`), page text

## Phase 5: Polish

- [ ] T016 [P] Docs: `docs/kumomta-config.md`, `docs/release-notes.md`
- [ ] T017 Speed with 10 million messages (SC-001)
- [ ] T018 Live check on kumod (quickstart); full test suite, clippy, review; record results here

**Order**: T001–T003, then US1, US2, US3. [P] tasks can run side by side.
