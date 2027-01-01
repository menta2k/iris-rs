# Validation guide — Task navigation and contextual links

Run from repository root after implementation. Use stable Rust, Node with npm, Playwright Chromium, real disposable PostgreSQL with TimescaleDB and Redis or Valkey, and the stub MTA. Set IRIS_TEST_DATABASE_URL and IRIS_TEST_REDIS_URL to isolated test services. Use fresh storage for the browser harness.

```bash
set -eu
: "${IRIS_TEST_DATABASE_URL:?}" "${IRIS_TEST_REDIS_URL:?}"
npm --prefix frontend ci
(cd frontend && npx playwright install chromium)
cargo build -p iris
cargo test --workspace --no-fail-fast
npm --prefix frontend test
npm --prefix frontend run lint
npm --prefix frontend run build
bash scripts/admin-browser.sh
```

## Fixture

Use an owner, mail-only, settings-only and signed-in account without resource permissions. Seed a paged result, a removed object, and an incident with a retained version.

## US1 — Find every existing page

Open every old bookmark as an owner, then repeat with restricted roles. Each authorized bookmark opens its original action and denied pages reveal no records.

Expected outcome — 49 of 49 links resolve and all 24 destinations are reachable by keyboard at 320 and 1440 pixels.

## US2 — Follow an entity and return

Follow a filtered incident to its configuration, cancel a dirty exit, then return. Repeat for each entity type with missing and forbidden targets.

Expected outcome — All 12 entity cases open the intended record or an explicit unavailable state. No repeated search is necessary.

## Negative controls

A deleted identity, ambiguous historical name or expired version must never open a different current object. A group with zero visible tabs disappears.

Repeat with restricted credentials and a stale selection. Verify no protected response or unintended write. Check `crates/iris-api/tests/contract/admin_access.rs` and `frontend/e2e/admin-unify-navigation.spec.ts` actually ran. Reject skips of required fixtures. Inspect audit and logs for secret leakage. Destroy only the disposable fixtures after recording results.


## Navigation baseline

The compatibility matrix is exercised by `frontend/tests/unify-navigation.spec.ts`. It checks all 49 listed paths against the Vue Router, 24 owner destinations and permission filtering. `frontend/tests/nav.spec.ts` checks legacy label search in the sidebar. The API fixture `admin_access::navigation_does_not_change_api_permissions` uses separate mail-only and settings-only credentials against the real contract database. The browser fixture checks a filtered Mail Logs bookmark, Settings access and a keyboard path at 320 pixels. The US2 browser fixture uses incident 43 on page 2 and a version 142 reference that becomes unavailable. Read access is covered by the browser owner and settings-only fixtures and by the contract mail-only, alerts-only and VMTA-only fixtures. Unit cases exercise accounts without the relevant resource permission across all 12 target types. Browser coverage includes canceling a dirty note and focus restoration on Back.

## Rollback

Deploy the previous frontend bundle if navigation must be rolled back. The previous URLs and server endpoints remain valid. No migration or policy reapply is required. Check signed-in access to Alerts and Mail Logs and verify a retained Config History bookmark after rollback.


## Verification results

- 271 frontend tests and 11 authenticated Chromium tests passed. The compatibility matrix resolved all 49 paths, with keyboard access to all 24 destinations at 320 and 1440 pixels.
- The incident fixture restored its original page, filter and focus. Negative cases verified stale versions, canceled navigation with dirty edits, permission denial without data, and no new writes.
- Full Rust and coverage runs each passed 1,329 tests with 29 ignored. Rust formatting, Clippy, policy byte comparisons, frontend build and lint passed.
- Workspace line coverage was 80.73%, with iris-api at 93.99%. Five crates fell below the 80% per-crate target. The five crates are iris, iris-acme, iris-llm, iris-monitoring and iris-redis. This change only adds Rust tests.
