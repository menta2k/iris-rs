# Tasks: Alerting and incidents

**Input**: [spec](./spec.md), [plan](./plan.md), [data model](./data-model.md), [API](./contracts/alerts-api.md)

## Phase 1: Foundation

- [ ] T001 [P] Tests of the state machine and of rule validation in `crates/iris-core/src/alert.rs`
- [ ] T002 Migration with default rules and permissions (data-model.md `alert_rules.name`, `alert_rules.kind`, `alert_rules.params`, `alert_rules.severity`, `alert_rules.for_secs`, `alert_rules.repeat_secs`, `alert_incidents.subject`, `alert_incidents.state`, `alert_events.kind`, `alert_silences.until`) in `crates/iris-db/migrations/0032_alerting.sql`

## Phase 2: User Story 1 - Hear about problems (P1)

- [ ] T003 [P] [US1] A test per condition: bad, good, unknown in `crates/iris-db/tests/alert_conditions.rs`
- [ ] T004 [P] [US1] Tests: one notification, repetition on failure, two leaders, in `crates/iris-workers/tests/alerts.rs`
- [ ] T005 [US1] Conditions, repository, job
- [ ] T006 [US1] Rule and incident endpoints with contract tests
- [ ] T007 [US1] Pages for incidents and rules; number in the header

## Phase 3: User Story 2 - Handle (P2)

- [ ] T008 [P] [US2] Tests for acknowledge, note, silence, maintenance
- [ ] T009 [US2] Endpoints and page

## Phase 4: User Story 3 - Context (P2)

- [ ] T010 [US3] Test and context in the incident, time line on the page

## Phase 5: Polish

- [ ] T011 [P] Docs, OpenAPI, release notes; remove the old monitor form
- [ ] T012 Live check on three nodes; full suite; review; record results
