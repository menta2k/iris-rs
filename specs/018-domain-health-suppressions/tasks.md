# Tasks: Domain health and suppression center

**Input**: [spec](./spec.md), [plan](./plan.md), [data model](./data-model.md), [API](./contracts/api.md)

## Phase 1: Foundation

- [X] T001 Migration (data-model.md `bounce_rules.position`, `bounce_rules.pattern`, `bounce_rules.action`, `bounce_rules.min_attempts`, `bounce_rules.suppress_ttl`, `domain_health.status`, `domain_health.results`, `dkim_rotations.selector`, `dkim_rotations.state`) in `crates/iris-db/migrations/0031_domain_health.sql`

## Phase 2: User Story 1 - Lookup (P1)

- [X] T002 [P] [US1] Repository tests: search, lookup, cause, letter case in `crates/iris-db/tests/suppression.rs`
- [X] T003 [US1] Repository, endpoints with contract tests in `crates/iris-api/src/handlers/suppressions.rs`
- [X] T004 [US1] Page `frontend/src/pages/domain-safety/Suppressions.vue` with tests

## Phase 3: User Story 2 - Import and export (P2)

- [X] T005 [P] [US2] Parser tests: separators, BOM, bad lines, formulas in `crates/iris-core/src/suppression_import.rs`
- [X] T006 [US2] Bulk merge with Redis in step, streaming export, endpoints, page

## Phase 4: User Story 3 - Bounce rules (P2)

- [X] T007 [P] [US3] Tests: matching, order, and equality with today's decision without rules in `crates/iris-core/src/bounce_rule.rs`
- [X] T008 [US3] Rules in log and DSN ingest in `crates/iris-workers/src/{settings,log_stream,dsn}.rs`
- [X] T009 [US3] Endpoints and page with test field

## Phase 5: User Story 4 - Domain checks (P2)

- [X] T010 [P] [US4] DMARC check in `crates/iris-selftest/src/dns.rs` with tests
- [X] T011 [US4] Leader job, repository, endpoints, page

## Phase 6: User Story 5 - Rotation (P3)

- [X] T012 [P] [US5] Tests: refused until published, switch, retirement, key never returned
- [X] T013 [US5] Repository, endpoints, page

## Phase 7: Polish

- [X] T014 [P] Docs, OpenAPI, release notes
- [X] T015 Speed: 100,000 lines, search in 1 million; live check; full suite; security review; record results

## Results

- **Tests**: 126 of 126 test programs (802 tests) with PostgreSQL and Redis, none skipped; after the review fixes the one test with the old CSV header was adjusted and its program run again. Frontend: 120 tests, type check, lint.
- **Speed**: import of 100,000 lines 4.2 s, again 0.3 s. With 1,000,002 entries: list 26-28 ms, search 5-59 ms, lookup 3-4 ms, export 2.2 s.
- **Live** (KumoMTA 2026.12.14, own DNS server): missing records are failing, not unknown; a key of more than 255 characters is found; mail is signed with the old key until the switch is applied, then with the new one; an unpublished key is refused; the old key and its file go after 7 days; a version from before the replacement can be restored and keeps the new key; an imported address and an own rule take effect. The policy remembers for up to a minute that an address was allowed.

## Review

An independent review found nothing critical. Fixed:

1. (high) No version from before a key replacement could be restored. Now the current key stays, and the plan says so.
2. (high) nginx refused imports of more than 1 MB.
3. An old key was removed although a lagging node still signed with it; its file could stay if the finished replacement was hidden.
4. Exported cells are quoted, so that `;` starts none. DMARC asks the domain and its organisation only (Public Suffix List). SPF: limits for empty lookups and mail servers. DKIM records without `v=` count.
5. The cause of an extended suppression, counts of own rules in the lookup, two people changing one bounce rule, selectors with dots (two keys could have shared a file), long names of old classifications.
