# Tasks: Domain health and suppression center

**Input**: [spec](./spec.md), [plan](./plan.md), [data model](./data-model.md), [API](./contracts/api.md)

## Phase 1: Foundation

- [ ] T001 Migration (data-model.md `bounce_rules.position`, `bounce_rules.pattern`, `bounce_rules.action`, `bounce_rules.min_attempts`, `bounce_rules.suppress_ttl`, `domain_health.status`, `domain_health.results`, `dkim_rotations.selector`, `dkim_rotations.state`) in `crates/iris-db/migrations/0031_domain_health.sql`

## Phase 2: User Story 1 - Lookup (P1)

- [ ] T002 [P] [US1] Repository tests: search, lookup, cause, letter case in `crates/iris-db/tests/suppression.rs`
- [ ] T003 [US1] Repository, endpoints with contract tests in `crates/iris-api/src/handlers/suppressions.rs`
- [ ] T004 [US1] Page `frontend/src/pages/domain-safety/Suppressions.vue` with tests

## Phase 3: User Story 2 - Import and export (P2)

- [ ] T005 [P] [US2] Parser tests: separators, BOM, bad lines, formulas in `crates/iris-core/src/suppression_import.rs`
- [ ] T006 [US2] Bulk merge with Redis in step, streaming export, endpoints, page

## Phase 4: User Story 3 - Bounce rules (P2)

- [ ] T007 [P] [US3] Tests: matching, order, and equality with today's decision without rules in `crates/iris-core/src/bounce_rule.rs`
- [ ] T008 [US3] Rules in log and DSN ingest in `crates/iris-workers/src/{settings,log_stream,dsn}.rs`
- [ ] T009 [US3] Endpoints and page with test field

## Phase 5: User Story 4 - Domain checks (P2)

- [ ] T010 [P] [US4] DMARC check in `crates/iris-selftest/src/dns.rs` with tests
- [ ] T011 [US4] Leader job, repository, endpoints, page

## Phase 6: User Story 5 - Rotation (P3)

- [ ] T012 [P] [US5] Tests: refused until published, switch, retirement, key never returned
- [ ] T013 [US5] Repository, endpoints, page

## Phase 7: Polish

- [ ] T014 [P] Docs, OpenAPI, release notes
- [ ] T015 Speed: 100,000 lines, search in 1 million; live check; full suite; security review; record results
