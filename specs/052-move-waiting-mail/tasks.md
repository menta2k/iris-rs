# Tasks: Move waiting mail to another group

## Phase 1: Core and KumoMTA request

- [X] T001 `QueueCommandKind::Move` and the JSON argument in crates/iris-core/src/queue.rs, with tests
- [X] T002 [P] crates/iris-core/src/queue_move.rs: movable queues, usable targets, reason text, counting; unit tests
- [X] T003 [P] `RebindRequest::move_to` in crates/iris-mta/src/admin.rs and `MtaCommand::MoveQueue` in crates/iris-mta/src/lib.rs, live.rs; tests of the request body

## Phase 2: Node worker (US1, US2)

- [X] T004 [US1] The node counts, moves, waits and reports in crates/iris-workers/src/queues.rs; tests in crates/iris-workers/tests

## Phase 3: Storage and API (US1–US4)

- [X] T005 Migration crates/iris-db/migrations/0048_queue_moves.sql
- [X] T006 [US4] crates/iris-db/src/repo/queue_moves.rs and the trait in iris-core; storage tests
- [X] T007 [US2] Contract tests crates/iris-api/tests/contract/queue_move.rs (options, refusals, move, list, audit)
- [X] T008 [US1] crates/iris-api/src/handlers/queue_move.rs, routes, OpenAPI
- [X] T009 [US3] Move by provider in the same handler
- [X] T010 [US4] Counting of arrived messages and the state `incomplete`

## Phase 4: Frontend

- [X] T011 [US1] frontend/src/components/QueueMoveDialog.vue, row action in frontend/src/pages/operations/Queues.vue, service functions; tests
- [X] T012 [US3] "Move by provider" on the Queues page
- [X] T013 [US4] Recent moves on the Queues page; label of the event in Mail Logs and on the investigation page

## Phase 5: Proof and polish

- [X] T014 Trial against real KumoMTA by quickstart.md, including the refusal
- [X] T015 Independent review; fix findings
- [X] T016 docs/queue-move.md, release notes
- [X] T017 fmt, clippy, all tests with PostgreSQL and Redis, frontend tests, lint, build
- [X] T018 Update spec.md with what was built differently
