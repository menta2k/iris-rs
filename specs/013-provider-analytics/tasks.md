# Tasks: Provider analytics

**Input**: [spec](./spec.md), [plan](./plan.md), [data model](./data-model.md), [API](./contracts/analytics-api.md)

## Phase 1: Foundation

- [X] T001 [P] Tests with real MX names and domains of the largest providers in `crates/iris-core/tests/provider.rs`
- [X] T002 [P] Tests for the rates, incl. unknown and few, in `crates/iris-core/src/analytics.rs`
- [X] T003 Migration (data-model.md `mail_stats_hourly.hour`, `mail_stats_hourly.provider`, `mail_stats_hourly.egress_source`, `mail_stats_hourly.domain`, `mail_stats_hourly.kind`, `mail_stats_hourly.count`) in `crates/iris-db/migrations/0028_provider_statistics.sql`
- [X] T004 Provider list, rates, and provider at ingest in `crates/iris-core/src/{provider,analytics,logrecord}.rs`

## Phase 2: User Story 1 - Providers (P1)

- [X] T005 [P] [US1] Repository tests: numbers equal raw events, late events, dropped raw data, catching up, in `crates/iris-db/tests/analytics.rs`
- [X] T006 [US1] Statistics repository in `crates/iris-db/src/repo/analytics.rs` and leader job in `crates/iris-workers/src/statistics.rs`
- [X] T007 [US1] Contract tests and `GET /analytics/providers` in `crates/iris-api/src/handlers/analytics.rs`
- [X] T008 [US1] Page and menu, tests, in `frontend/src/pages/Providers.vue`

## Phase 3: User Story 2 - Sources, course, reasons (P2)

- [X] T009 [P] [US2] Tests for sources, timeline and reasons
- [X] T010 [US2] Endpoints, and detail view with chart

## Phase 4: User Story 3 - Dashboard (P2)

- [X] T011 [P] [US3] Test that a recorded bounce is counted in `crates/iris-api/tests/contract/analytics.rs`
- [X] T012 [US3] Dashboard queries from statistics in `crates/iris-db/src/repo/dashboard.rs`; top providers on the page

## Phase 5: Polish

- [X] T013 [P] Docs and release notes
- [X] T014 Speed with 10 million messages; full suite; browser check; record results

## Results (2026-12-27)

- Live with KumoMTA: 3 deliveries and 1 bounce were counted after 60 s (limit 120 s), the
  dashboard showed the bounce, and records without a provider were counted afterwards.
- 10 million results and 10 million events in 90 days: provider table 0.13 s, course
  0.08 s, reasons 0.12 s, dashboard 0.3 s. Counting all of it once took 147 s. The counts
  take 78 MB.
- Found by measuring: `mail_events` had no index by time, and a limit read from a table
  kept TimescaleDB from skipping chunks. Together that made catching up take hours.
- Migrations 0027 and 0028 were applied to a database with compressed mail records.
- Browser at 1440 and 390 px: no overflow. The colour validator was not available, so each
  chart has one colour, labels and a table.
- Changed from the plan: hours are caught up one by one instead of day by day, for at most
  20 s per minute; an event now takes about 800 bytes (two more indexes).
- Fixed after the review: deferral rates use only hours in which failed attempts were
  recorded; only verified abuse and fraud reports are complaints; the search for new mail
  is limited to 14 days, so it does not read all compressed data; own routes count nowhere;
  a kind whose raw data is gone keeps its count when an hour is counted again; the
  dashboard says while older mail is still being counted.
