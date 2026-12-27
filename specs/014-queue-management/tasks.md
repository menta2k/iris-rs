# Tasks: Queue management

**Input**: [spec](./spec.md), [plan](./plan.md), [data model](./data-model.md), [API](./contracts/queues-api.md)

## Phase 1: Foundation

- [ ] T001 [P] Adapter tests against a fake admin API: durations sent, retry body, suspensions parsed, age from id, in `crates/iris-mta/tests/admin_api.rs`
- [ ] T002 Migration (data-model.md `node_queues.node_id`, `node_queues.messages`, `queue_suspensions.queue`, `queue_suspensions.node_id`, `queue_suspensions.reason`, `node_commands.kind`, `node_commands.state`, `node_commands.result`) in `crates/iris-db/migrations/0029_queue_management.sql`
- [ ] T003 Adapter: durations, retry, inspect, list suspensions in `crates/iris-mta/src/{admin,live}.rs`; types in `crates/iris-core/src/queue.rs`

## Phase 2: User Story 1 - Correct actions (P1)

- [ ] T004 [P] [US1] Repository tests: suspensions, claiming and expiry of commands in `crates/iris-db/tests/queues.rs`
- [ ] T005 [P] [US1] Worker tests: adds missing, removes own only, survives a restart of kumod in `crates/iris-workers/tests/queues.rs`
- [ ] T006 [US1] Repository and worker in `crates/iris-db/src/repo/queues.rs`, `crates/iris-workers/src/queues.rs`
- [ ] T007 [US1] Contract tests, action endpoint with audit in `crates/iris-api/src/handlers/queues.rs`

## Phase 3: User Story 2 - All nodes (P1)

- [ ] T008 [P] [US2] Tests: several nodes together, old numbers, growth, filter
- [ ] T009 [US2] Reporting in the worker, list endpoint
- [ ] T010 [US2] Page `frontend/src/pages/operations/Queues.vue`, menu; the console links to it

## Phase 4: User Story 3 - Retry and reasons (P2)

- [ ] T011 [P] [US3] Tests for retry and errors
- [ ] T012 [US3] Retry, errors endpoint, page

## Phase 5: Polish

- [ ] T013 [P] Docs and release notes (incl. the wrong 5 minutes)
- [ ] T014 Live check on one and three nodes; full suite; review; record results
