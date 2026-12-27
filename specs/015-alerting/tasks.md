# Tasks: Alerting and incidents

**Input**: [spec](./spec.md), [plan](./plan.md), [data model](./data-model.md), [API](./contracts/alerts-api.md)

## Phase 1: Foundation

- [X] T001 [P] Tests of the state machine and of rule validation in `crates/iris-core/src/alert.rs`
- [X] T002 Migration with default rules and permissions (data-model.md `alert_rules.name`, `alert_rules.kind`, `alert_rules.params`, `alert_rules.severity`, `alert_rules.for_secs`, `alert_rules.repeat_secs`, `alert_incidents.subject`, `alert_incidents.state`, `alert_events.kind`, `alert_silences.until`) in `crates/iris-db/migrations/0032_alerting.sql`

## Phase 2: User Story 1 - Hear about problems (P1)

- [X] T003 [P] [US1] A test per condition: bad, good, unknown in `crates/iris-db/tests/alert_conditions.rs`
- [X] T004 [P] [US1] Tests: one notification, repetition on failure, two leaders, in `crates/iris-workers/tests/alerts.rs`
- [X] T005 [US1] Conditions, repository, job
- [X] T006 [US1] Rule and incident endpoints with contract tests
- [X] T007 [US1] Pages for incidents and rules; number in the header

## Phase 3: User Story 2 - Handle (P2)

- [X] T008 [P] [US2] Tests for acknowledge, note, silence, maintenance
- [X] T009 [US2] Endpoints and page

## Phase 4: User Story 3 - Context (P2)

- [X] T010 [US3] Test and context in the incident, time line on the page

## Phase 5: Polish

- [X] T011 [P] Docs, OpenAPI, release notes; remove the old monitor form
- [X] T012 Live check on three nodes; full suite; review; record results

## Results

- Full suite: 128 test programs, 832 tests, nothing skipped. Frontend: 24 files, 133 tests. clippy and fmt clean.
- Three nodes with real KumoMTA: a stopped node was notified after 145 s (SC-001), its return after 168 s. A restart of the leader in between sent nothing twice (SC-003). A silenced problem was recorded and not sent, and sent after the silence ended. A failing receiver was visible in the incident and got the notification when it worked again. The version applied before was on the time line (US3).
- SC-002 is covered by tests of the state machine in `crates/iris-core/src/alert_tests.rs`.
- The old `monitor_settings` have no form in the frontend, so there was nothing to remove.

## Review

An independent review found 15 points, all handled:

- Missing data counted as recovery: queues without a known age, rates of too few messages, results cut at 200. All are "not known" now. The age of small queues is looked up in turn.
- An address stayed listed for ever if one list never answers.
- A channel added to a rule did not hear of open incidents; an end could be sent without its start.
- Answers of receivers were shown to everybody who reads incidents; they are only in the log now.
- Certificates that wait for renewal counted as fine; the text for a deleted rule said "over"; the time line lost what is closest to the start on busy systems.
- Workers that fail every few seconds, stale pending incidents, imports from Redis, an empty list of failing checks, an index, and wording.

Also fixed: the forms of 018 (bounce rules, suppressions, import) opened at the end of the page instead of at the side.
