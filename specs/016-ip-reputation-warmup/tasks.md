# Tasks: IP reputation and adaptive warm-up

**Input**: [spec](./spec.md), [plan](./plan.md), [data model](./data-model.md), [API](./contracts/api.md)

## Phase 1: Foundation

- [ ] T001 [P] Tests: plan validation, proposal, limit per node, next step, decision, in `crates/iris-core/src/warmup.rs`
- [ ] T002 Migration (data-model.md `warmup_schedules.vmta_id`, `warmup_schedules.plan`, `warmup_schedules.stage`, `warmup_schedules.status`, `warmup_schedules.pause_reason`, `warmup_schedules.max_bounce_rate`, `warmup_schedules.max_deferral_rate`, `warmup_schedules.max_complaint_rate`, `ip_health.listed_on`) in `crates/iris-db/migrations/0033_ip_reputation.sql`

## Phase 2: User Story 1 - Limits (P1)

- [ ] T003 [P] [US1] Render tests: golden unchanged, limit read from Redis, fallback, in `crates/iris-policy/tests/warmup.rs`
- [ ] T004 [US1] Snapshot and template
- [ ] T005 [US1] Repository, leader job that moves on and writes the limit, with tests, in `crates/iris-workers/src/warmup.rs`
- [ ] T006 [US1] Endpoints with contract tests, page `frontend/src/pages/outbound/Warmup.vue`

## Phase 3: User Story 2 - Sending IPs (P1)

- [ ] T007 [P] [US2] Tests for the state of an IP in `crates/iris-core/src/ip_health.rs`
- [ ] T008 [US2] Move the blocklist check into a library; job; endpoints; page

## Phase 4: User Story 3 - Bad signals (P2)

- [ ] T009 [P] [US3] Tests: pause, step back, resume by itself
- [ ] T010 [US3] Signals in the job; alert rule kind for a paused warm-up

## Phase 5: Polish

- [ ] T011 [P] Docs, OpenAPI, release notes
- [ ] T012 Live check on kumod (SC-001); full suite; review; record results
