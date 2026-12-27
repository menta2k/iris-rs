# Tasks: IP reputation and adaptive warm-up

**Input**: [spec](./spec.md), [plan](./plan.md), [data model](./data-model.md), [API](./contracts/api.md)

## Phase 1: Foundation

- [X] T001 [P] Tests: plan validation, proposal, limit per node, next step, decision, in `crates/iris-core/src/warmup.rs`
- [X] T002 Migration (data-model.md `warmup_schedules.vmta_id`, `warmup_schedules.plan`, `warmup_schedules.stage`, `warmup_schedules.status`, `warmup_schedules.pause_reason`, `warmup_schedules.max_bounce_rate`, `warmup_schedules.max_deferral_rate`, `warmup_schedules.max_complaint_rate`, `ip_health.listed_on`) in `crates/iris-db/migrations/0033_ip_reputation.sql`

## Phase 2: User Story 1 - Limits (P1)

- [X] T003 [P] [US1] Render tests: golden unchanged, limit read from Redis, fallback, in `crates/iris-policy/tests/warmup.rs`
- [X] T004 [US1] Snapshot and template
- [X] T005 [US1] Repository, leader job that moves on and writes the limit, with tests, in `crates/iris-workers/src/warmup.rs`
- [X] T006 [US1] Endpoints with contract tests, page `frontend/src/pages/outbound/Warmup.vue`

## Phase 3: User Story 2 - Sending IPs (P1)

- [X] T007 [P] [US2] Tests for the state of an IP in `crates/iris-core/src/ip_health.rs`
- [X] T008 [US2] Move the blocklist check into a library; job; endpoints; page

## Phase 4: User Story 3 - Bad signals (P2)

- [X] T009 [P] [US3] Tests: pause, step back, resume by itself
- [X] T010 [US3] Signals in the job; alert rule kind for a paused warm-up

## Phase 5: Polish

- [X] T011 [P] Docs, OpenAPI, release notes
- [X] T012 Live check on kumod (SC-001); full suite; review; record results

## Results

- Full suite: 130 test programs, 869 tests, nothing skipped. Frontend: 25 files, 140 tests. clippy and fmt clean.
- Live, one node with real KumoMTA: of 60 messages to a group of two VMTAs, the one being warmed up (480 a day) took 21 and the other 39. The next day's number was used without Apply (SC-001). With Redis stopped, the last number stayed; after a restart of KumoMTA without Redis, that of the first day was used; with Redis back, the current one again.
- `1/day,max_burst=1` let 1 of 8 messages through.
- An upgrade of a database of 015 was done in place.
- SC-002 and SC-003 follow from the intervals of the jobs (1 minute; 4 hours) and are covered by `crates/iris-workers/tests/warmup.rs`.

## Review

An independent review found 8 points:

- A VMTA that got another address kept its day. It begins anew now, and the address is part of the key in Redis.
- In pinned groups, mail over the number could not go elsewhere. Pools of a source that is being warmed up now have the others as well.
- A draft could be moved to a VMTA that already has a warm-up, or that does not exist.
- With traffic shaping on or the VMTA off, the page said that Apply was missing. Nothing is paused any more that is not in force.
- Two people could overwrite each other's changes. A pause by Iris could not be made permanent.
- During a renaming, the pages looked for mail under the new name too early. Mail from before a renaming is still not counted; this is documented.
- The comment about very small numbers was not exact.

Found on the way: the lookup of suppressions had no time limit, so KumoMTA took no mail while Redis was away. Fixed separately.
