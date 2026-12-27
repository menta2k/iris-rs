---
description: "Task list for 009-runtime-reliability"
---

# Tasks: Runtime reliability

**Input**: Design documents from `/specs/009-runtime-reliability/`

**Prerequisites**: plan.md, spec.md, research.md, data-model.md, contracts/runtime.md

**Tests**: Required by constitution Principle III. Write them first and see them fail.

**Format**: `[ID] [P?] [Story] Description`. [P] = different files, no unfinished dependency.

## Phase 1: Setup

- [X] T001 Create migration `crates/iris-db/migrations/0023_runtime_reliability.sql` with the new tables and `DsnMessage.stream_id` from `data-model.md`, including the constraints of data-model.md `WorkerStatus.state`, `WorkerStatus.restarts`, `SoftBounceCounter.count` and `SuppressionImport.id`
- [X] T002 [P] Extend `crates/iris-db/tests/migrations.rs` to check 0023 on an empty and a populated database
- [X] T003 [P] Record baseline ingest throughput (10,000 records) with an ignored test in `crates/iris-workers/tests/ingest_throughput.rs`

## Phase 2: Foundational (blocks all stories)

- [X] T004 [P] Failing tests in `crates/iris-redis/tests/handle.rs`: handle created while Redis is down connects later; shared clones; single and cluster configuration
- [X] T005 Implement `RedisHandle` in `crates/iris-redis/src/handle.rs`
- [X] T006 [P] Failing tests in `crates/iris-workers/tests/supervisor.rs`: backoff grows to 30s and resets after 60s healthy (paused tokio time); state transitions of data-model.md `WorkerStatus.state`; repeated identical errors are recorded once, then every 5 minutes
- [X] T007 Move the supervisor from `crates/iris-workers/src/lib.rs` to `crates/iris-workers/src/supervisor.rs`; add backoff, `WorkerRegistry`, `beat()` and error throttling (FR-007, FR-016)
- [X] T008 Move worker wiring from `bin/iris/src/main.rs` to `bin/iris/src/workers.rs` with no behavior change

**Checkpoint**: existing tests pass; no user-visible change.

## Phase 3: User Story 1 - Bounces always suppress (P1) 🎯 MVP

**Goal**: one durable, visible, self-repairing suppression list.

**Independent test**: quickstart steps 2, 3, 5 and 7.

- [X] T009 [P] [US1] Failing repository tests in `crates/iris-db/tests/ingest.rs`: mail record and suppression commit together; a forced failure leaves neither; a duplicate changes nothing; two concurrent inserts give one row
- [X] T010 [P] [US1] Failing tests in `crates/iris-db/tests/suppression.rs` for precedence (data-model.md `Suppression.source`, `Suppression.expires_at`), address handling (data-model.md `Suppression.address`) and marker versions (data-model.md `SuppressionCacheSync.version`)
- [X] T011 [P] [US1] Failing tests in `crates/iris-workers/tests/suppression_sync.rs`: Redis down then up; flushed Redis is reseeded; delete while down; two mail classes with one deleted; remaining TTL is kept; no key is deleted before the import completes
- [X] T012 [P] [US1] Failing tests in `crates/iris-core/tests/deliverability.rs` for `bounce_fault` with real responses from Gmail, Microsoft, Yahoo and Postfix: each code group in research D11, no code, conflicting phrases, and a DSN whose body mentions other codes (FR-018)
- [X] T013 [US1] Move suppression code from `crates/iris-db/src/repo/deliverability.rs` to `crates/iris-db/src/repo/suppression.rs`; apply the write rules of data-model.md `Suppression.source`, `Suppression.expires_at` and `Suppression.address`; mark data-model.md `SuppressionCacheSync.address` in the same transaction on create and delete (FR-002, FR-005)
- [X] T014 [US1] Add the ingest transaction with advisory lock in `crates/iris-db/src/repo/ingest.rs` and its trait in `crates/iris-core/src/repo.rs` (FR-001, FR-006)
- [X] T015 [US1] Implement `bounce_fault` in `crates/iris-core/src/deliverability.rs` and use it in `crates/iris-workers/src/log_stream.rs` and `crates/iris-workers/src/dsn.rs` in place of `is_hard_bounce` and `classification_suppresses` (FR-018)
- [X] T016 [US1] Use the T014 transaction in `crates/iris-workers/src/log_stream.rs`; replace `Suppressor` with a cache write after commit
- [X] T017 [US1] Implement the sync worker with sentinel reseed in `crates/iris-workers/src/suppression_sync.rs`, clearing markers by data-model.md `SuppressionCacheSync.version` (FR-003)
- [X] T018 [US1] Implement the import of Redis-only suppressions, scanning every primary, tracked by data-model.md `SuppressionImport.completed_at`, in `crates/iris-workers/src/suppression_sync.rs`; repeat once after 24 hours (FR-004)
- [X] T019 [US1] Test the import against cluster-mode Valkey in `tests/e2e-cluster/v6_suppression_import.sh`

**Checkpoint**: MVP. Bounces are durable and visible.

## Phase 4: User Story 2 - Recovery without restart (P1)

**Goal**: workers survive any start order. **Independent test**: quickstart step 1.

- [X] T020 [P] [US2] Failing tests in `crates/iris-workers/tests/worker_recovery.rs`: Redis absent at spawn then started; Redis restarted mid-run; Postgres down then up; no event lost
- [X] T021 [P] [US2] Failing tests in `crates/iris-redis/tests/streams.rs`: a new group reads earlier events; an existing group keeps its position
- [X] T022 [P] [US2] Failing tests in `crates/iris-workers/tests/ingestors.rs`: DSN retried after a temporary failure gives one row; a record without an id is dead-lettered; a failed dead-letter write leaves the entry pending
- [X] T023 [US2] Create new groups at `0` in `crates/iris-redis/src/streams.rs` (FR-009)
- [X] T024 [US2] Connect inside `run()` for the log and DSN workers; always spawn them in `bin/iris/src/workers.rs` (FR-007)
- [X] T025 [US2] Add reclaim and duplicate detection by data-model.md `DsnMessage.stream_id` to `crates/iris-workers/src/dsn.rs`, writing the DSN and suppression through the T014 transaction (FR-006, FR-008)
- [X] T026 [US2] Separate permanent from temporary errors in `crates/iris-workers/src/log_stream.rs` and `dsn.rs`; stop ignoring reclaim errors (FR-008)
- [X] T027 [US2] Use `RedisHandle` for the injection auth cache, config kicker, buffer probe and suppression cache in `bin/iris/src/main.rs`; default the consumer name to the node id in cluster mode

## Phase 5: User Story 3 - Settings take effect (P2)

**Goal**: saved settings drive the workers. **Independent test**: quickstart step 4.

- [X] T028 [P] [US3] Failing tests in `crates/iris-workers/tests/settings.rs`: change visible within 10s; last good value on failure; workers wait before the first read; auto-suppress off; TTL and TTL 0; soft-bounce threshold, reset on delivery and 30-day window; unverified complaint withheld
- [X] T029 [P] [US3] Failing contract tests in `crates/iris-api/tests/contract/settings.rs`: range checks, `applies` map, audit entry
- [X] T030 [P] [US3] Tests in `crates/iris-policy/tests/`: a set bounce domain is rendered when VERP is on; empty or VERP off is byte-identical (FR-011, FR-017)
- [X] T031 [US3] Implement `SettingsProvider` in `crates/iris-workers/src/settings.rs` and use it in `log_stream.rs`, `dsn.rs` and `fbl.rs` (FR-010)
- [X] T032 [US3] Count soft bounces in `crates/iris-db/src/repo/ingest.rs` per data-model.md `SoftBounceCounter.address`, `SoftBounceCounter.count` and `SoftBounceCounter.last_at`
- [X] T033 [US3] Validate data-model.md `GlobalSettings.suppression_ttl_secs`, `GlobalSettings.soft_bounce_threshold` and `GlobalSettings.bounce_domain`, audit changes and return `applies` in `crates/iris-api/src/handlers/operations.rs` (FR-013)
- [X] T034 [US3] Pass the bounce domain into `crates/iris-policy/src/apply.rs` `global()` (FR-011)
- [X] T035 [US3] Show when each setting applies in `frontend/src/pages/operations/Operations.vue`, with a test in `frontend/tests/` (FR-012)

## Phase 6: User Story 4 - Worker health (P2)

**Goal**: one page answers "is processing healthy?". **Independent test**: stop Redis and watch the page.

- [X] T036 [P] [US4] Failing tests: repository in `crates/iris-db/tests/worker_status.rs`; contract for `GET /workers`, dashboard flag and metrics in `crates/iris-api/tests/contract/workers.rs`, including stalled, Redis down and 403
- [X] T037 [US4] Implement `crates/iris-db/src/repo/worker_status.rs` with data-model.md `WorkerStatus.node_id`, `WorkerStatus.worker`, `WorkerStatus.heartbeat_at`, `WorkerStatus.started_at`, `WorkerStatus.last_success_at` and the limit on `WorkerStatus.last_error`; publish every 10s from the supervisor; add lag to `crates/iris-redis/src/streams.rs`; add `crates/iris-api/src/handlers/workers.rs`, dashboard flag and metrics (FR-014, FR-015)
- [X] T038 [US4] Turn `frontend/src/pages/operations/WorkerErrors.vue` into a Workers page (now `Workers.vue`) (status, streams, errors) and add the warning to `frontend/src/pages/Dashboard.vue`, with tests in `frontend/tests/`

## Phase 7: Polish

- [X] T039 Compare throughput with T003; it must be within 10%
- [X] T040 [P] Update OpenAPI in `crates/iris-api/src/routes.rs`, `docs/configuration.md` and `docs/clustering.md`; write the release note on suppression expiry, recipient-fault suppression and the bounce domain
- [X] T041 Run quickstart.md in full, including the 10-minute outage, and record the results here
- [X] T042 Security review of ingest, settings and status output; run the full workspace tests against real services with no `skipping` lines

### Results (2026-12-27)

- **T039**: 830 to 842 records/s against about 863 before (797 to 897): 3% slower, limit 10%.
- **T041**: all steps of quickstart.md pass with the real binary, Redis 7 and TimescaleDB on Postgres 16. Redis down for 10 minutes: 2 error rows per worker, all running 49 seconds after its return. Postgres down for 10 minutes: all 300 events that arrived meanwhile were stored and suppressed 5 seconds after its return. The full mail and cluster e2e stacks were not run.
- **T042**: fixed: a crafted bounce message could keep the DSN worker busy for hours; the dead-letter stream had no size limit; a NUL byte made a bounce unstorable. Workspace tests: 536 passed, none skipped.
- **Also fixed, older than this spec**: a signed return address proves only which message bounced, so anyone who had received a mail could forge bounces that suppress any address. Only the recipient recorded in Mail Logs is suppressed now, and nobody without `IRIS_VERP_SECRET`.

## Dependencies

- Phase 1 → Phase 2 → US1. US2 needs T014. US3 needs T014 and T031 after T024. US4 needs only Phase 2.
- After US1, US4 can run in parallel with US2 and US3.

## Parallel examples

- US1 tests: T009, T010, T011, T012. US2 tests: T020, T021, T022. US3 tests: T028, T029, T030.

## Implementation strategy

Ship US1 and US2 together as the first release, since both prevent data loss. US3 and US4 can follow.
