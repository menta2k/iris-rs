# Tasks: Queue management

**Input**: [spec](./spec.md), [plan](./plan.md), [data model](./data-model.md), [API](./contracts/queues-api.md)

## Phase 1: Foundation

- [X] T001 [P] Adapter tests against a fake admin API: durations sent, retry body, suspensions parsed, age from id, in `crates/iris-mta/tests/admin_api.rs`
- [X] T002 Migration (data-model.md `node_queues.node_id`, `node_queues.messages`, `queue_suspensions.queue`, `queue_suspensions.node_id`, `queue_suspensions.reason`, `node_commands.kind`, `node_commands.state`, `node_commands.result`) in `crates/iris-db/migrations/0029_queue_management.sql`
- [X] T003 Adapter: durations, retry, inspect, list suspensions in `crates/iris-mta/src/{admin,live}.rs`; types in `crates/iris-core/src/queue.rs`

## Phase 2: User Story 1 - Correct actions (P1)

- [X] T004 [P] [US1] Repository tests: suspensions, claiming and expiry of commands in `crates/iris-db/tests/queues.rs`
- [X] T005 [P] [US1] Worker tests: adds missing, removes own only, survives a restart of kumod in `crates/iris-workers/tests/queues.rs`
- [X] T006 [US1] Repository and worker in `crates/iris-db/src/repo/queues.rs`, `crates/iris-workers/src/queues.rs`
- [X] T007 [US1] Contract tests, action endpoint with audit in `crates/iris-api/src/handlers/queues.rs`

## Phase 3: User Story 2 - All nodes (P1)

- [X] T008 [P] [US2] Tests: several nodes together, old numbers, growth, filter
- [X] T009 [US2] Reporting in the worker, list endpoint
- [X] T010 [US2] Page `frontend/src/pages/operations/Queues.vue`, menu; the console links to it

## Phase 4: User Story 3 - Retry and reasons (P2)

- [X] T011 [P] [US3] Tests for retry and errors
- [X] T012 [US3] Retry, errors endpoint, page

## Phase 5: Polish

- [X] T013 [P] Docs and release notes (incl. the wrong 5 minutes)
- [X] T014 Live check on one and three nodes; full suite; review; record results

## Results (2026-12-27)

- Live, one node with kumod 2026.12.14: an action on `sink.test` left `pool-b@sink.test`
  alone; the suspension was back after a restart of kumod; one of 60 seconds ended after
  60 seconds and its mail went out at once; mail sent after a bounce was delivered.
- Live, three nodes: numbers added up; suspended on three nodes in 1 second and resumed
  on one; with one node stopped, a bounce was reported as done on two and "no answer" on
  the third after 10 seconds, and the last numbers of that node stayed, marked as old.
- Growth over an hour is covered by tests only, not by an hour of real mail.

### Review (2026-12-27)

All nine findings are fixed: the bounce question counts the chosen nodes; resuming one node
leaves the others suspended; a suspension of others for a whole domain is not ended; reports
are a job of their own, so that they do not delay commands; a held or failed queue is not
reported as resumed; growth counts queues that drained; a node that is gone can be
forgotten; one failing suspension does not stop the others. Listing 200 of 10,000 queues on
5 nodes takes about 30 ms. kumod keeps suspensions apart that differ only in `queue_names`
(checked live).
