# Validation guide — Unified message search and investigation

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

Seed one recipient with two deferrals followed by delivery, a second message without facts and a retained configuration. Use the existing stream mock for two new events.

## US1 — Find messages or watch events

Search for a recipient with three attempts. Switch to Live events, pause during two arrivals, resume and return to Search. Verify the grouped row, event rows and original filters.

Expected outcome — One grouped message remains distinct from three recorded attempts and two paused arrivals are counted once.

## US2 — Investigate from either list

Open the same fixture from both lists. Compare its timeline and version, then go Back. Repeat with recording disabled and a deleted rule.

Expected outcome — Both entry points reach the same investigation in one action with zero secondary searches.

## Negative controls

An event without a usable message identifier still opens raw details. A missing historical fact stays unknown. Changing tabs during a late response must never replace a newer selection.

Repeat with restricted credentials and a stale selection. Verify no protected response or unintended write. Check `crates/iris-api/tests/contract/investigation.rs` and `frontend/e2e/admin-unify-messages.spec.ts` actually ran. Reject skips of required fixtures. Inspect audit and logs for secret leakage. Destroy only the disposable fixtures after recording results.


## Fixture details

- `unified-fixture` groups two deferrals and one delivery under one KumoMTA ID. The browser fixture records version 142 and uses a retired routing rule. The orphan event supplies a receiver reply with no message ID.
- The controlled stream sends two mail event frames while paused. The test verifies a single open subscription on Live events and zero after returning to Search. It checks that sender filtering stays in Search and the recipient transfers to Live events.
- The real database contract checks the recorded transport ID and both refusals for event or header IDs. The settings-only role receives no investigation data. A pre-existing fixture covers mail without recorded facts.

## Rollback

Deploy the previous frontend bundle to restore the previous Messages and Mail Logs views. Reopen the two legacy URLs and check a known message's investigation link. The server endpoints, data and generated policy are compatible with either frontend.

## Verification results

- 275 frontend tests and 13 authenticated Chromium tests passed. Both lists opened the same investigation and restored the originating keyboard focus. The raw orphan record remained available.
- The normal and instrumented Rust workspace runs each passed 1,330 tests, with 29 ignored. Seven investigation API contracts, policy byte comparisons, formatting, Clippy, production build and ESLint all passed.
- Workspace line coverage was 80.74%. The binary, iris-acme, iris-llm, iris-monitoring and iris-redis remain below the 80% per-crate target recorded in 043. No Rust runtime files changed.
