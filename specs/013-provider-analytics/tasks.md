# Tasks: Provider analytics

**Input**: [spec](./spec.md), [plan](./plan.md), [data model](./data-model.md), [API](./contracts/analytics-api.md)

## Phase 1: Foundation

- [ ] T001 [P] Tests with real MX names and domains of the largest providers in `crates/iris-core/tests/provider.rs`
- [ ] T002 [P] Tests for the rates, incl. unknown and few, in `crates/iris-core/src/analytics.rs`
- [ ] T003 Migration (data-model.md `mail_stats_hourly.hour`, `mail_stats_hourly.provider`, `mail_stats_hourly.egress_source`, `mail_stats_hourly.domain`, `mail_stats_hourly.kind`, `mail_stats_hourly.count`) in `crates/iris-db/migrations/0028_provider_statistics.sql`
- [ ] T004 Provider list, rates, and provider at ingest in `crates/iris-core/src/{provider,analytics,logrecord}.rs`

## Phase 2: User Story 1 - Providers (P1)

- [ ] T005 [P] [US1] Repository tests: numbers equal raw events, late events, dropped raw data, catching up, in `crates/iris-db/tests/analytics.rs`
- [ ] T006 [US1] Statistics repository in `crates/iris-db/src/repo/analytics.rs` and leader job in `crates/iris-workers/src/statistics.rs`
- [ ] T007 [US1] Contract tests and `GET /analytics/providers` in `crates/iris-api/src/handlers/analytics.rs`
- [ ] T008 [US1] Page and menu, tests, in `frontend/src/pages/Providers.vue`

## Phase 3: User Story 2 - Sources, course, reasons (P2)

- [ ] T009 [P] [US2] Tests for sources, timeline and reasons
- [ ] T010 [US2] Endpoints, and detail view with chart

## Phase 4: User Story 3 - Dashboard (P2)

- [ ] T011 [P] [US3] Test that a recorded bounce is counted in `crates/iris-api/tests/contract/operations.rs`
- [ ] T012 [US3] Dashboard queries from statistics in `crates/iris-db/src/repo/dashboard.rs`; top providers on the page

## Phase 5: Polish

- [ ] T013 [P] Docs and release notes
- [ ] T014 Speed with 10 million messages; full suite; browser check; record results
