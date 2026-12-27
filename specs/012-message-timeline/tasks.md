# Tasks: Message timeline

**Input**: [spec](./spec.md), [plan](./plan.md), [data model](./data-model.md), [API](./contracts/messages-api.md)

## Phase 1: Foundation

- [X] T001 [P] Tests for final and other events, event key and precise time in `crates/iris-core/tests/message_event.rs`
- [X] T002 Migration with `mail_events` and the changed tables (data-model.md `mail_events.occurred_at`, `mail_events.event_key`, `mail_events.kumo_id`, `mail_events.type`, `mail_events.attempt`, `global_settings.record_message_events`) in `crates/iris-db/migrations/0027_message_events.sql`
- [X] T003 Event type, key and new record fields in `crates/iris-core/src/{message_event,logrecord,repo}.rs`

## Phase 2: User Story 1 - Find a message (P1)

**Test**: delivery, bounce message and complaint of one message appear in order.

- [X] T004 [P] [US1] Repository tests: search by each term, letter case, range, paging, timeline order in `crates/iris-db/tests/messages.rs`
- [X] T005 [P] [US1] Contract tests incl. 400, 403 and 404 in `crates/iris-api/tests/contract/messages.rs`
- [X] T006 [US1] Repository in `crates/iris-db/src/repo/messages.rs`
- [X] T007 [US1] Link bounce messages and complaints by verified signature (data-model.md `dsn_messages.message_id`, `feedback_reports.message_id`) in `crates/iris-workers/src/{dsn,fbl}.rs`
- [X] T008 [US1] Endpoints and OpenAPI in `crates/iris-api/src/handlers/messages.rs`
- [X] T009 [US1] Search page, timeline component, link from Mail Logs, menu, tests in `frontend/src/pages/operations/Messages.vue`, `frontend/tests/messages.spec.ts`

## Phase 3: User Story 2 - Receptions and retries (P2)

**Test**: reception, two failures and the delivery appear once each.

- [X] T010 [P] [US2] Tests: golden policy unchanged when off, filter gone when on, for both transports, in `crates/iris-policy/tests/log_transport.rs`
- [X] T011 [P] [US2] Ingest tests: retry before result, duplicates, requeue does not become the result, in `crates/iris-db/tests/messages.rs` and `crates/iris-workers/tests/log_stream.rs`
- [X] T012 [US2] Route events in `crates/iris-workers/src/log_stream.rs`
- [X] T013 [US2] Setting in snapshot, template, settings API and page

## Phase 4: User Story 3 - Cost (P2)

- [X] T014 [P] [US3] Tests for the estimate and retention of `mail_events` in `crates/iris-db/tests/{messages,retention}.rs`
- [X] T015 [US3] Measure the size per event; estimate, retention policy (data-model.md `retention_policies`), page text

## Phase 5: Polish

- [X] T016 [P] Docs: `docs/kumomta-config.md`, `docs/release-notes.md`
- [X] T017 Speed with 10 million messages (SC-001)
- [X] T018 Live check on kumod (quickstart); full test suite, clippy, review; record results here

**Order**: T001–T003, then US1, US2, US3. [P] tasks can run side by side.

## Results (2026-12-27)

- Backend: 118 test programs, 701 tests passed, none skipped; clippy and fmt clean. Frontend: 81 tests, types and lint clean.
- **Size (SC-003)**: 706 bytes per event with indexes, measured with 10 million events; the page calculates with 750. Compressed: 111.
- **Speed (SC-001)**, 10 million results and 10 million events in 90 days, slowest of three runs: not compressed 268 ms at most for every search over 7 and 90 days. With everything older than 2 days compressed: 7 days 0.3 s by recipient (1.6 s by a sender of all mail), 30 days 2.3 s, 90 days 7.5 s. The target is therefore missed for long periods in compressed data. By default only events are compressed, and they are deleted after 30 days. An index cannot help, because compressed data has none for `lower(recipient)`.
- **Index build on upgrade**: 13 s for 2 million records.
- **Live with kumod 2026.12.14**: reception, refused attempt, requeue and delivery appear once and in order; turning the setting off restores the exact policy; no restart is needed for it.
- **Review found and fixed**: with signed return addresses the sender could not be found, because the log had the return address (now the policy passes the original on; checked live); bounce messages showed their mail headers instead of the reason; the page after result 1,000 was offered but refused; the note about missing details followed the saved instead of the applied setting.
- **Known limit**: a node with an earlier version stores receptions as results. The page and the release notes say to update all nodes first; nothing enforces it.
