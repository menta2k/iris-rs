# Validation guide — Sending domain management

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

Seed one partial setup, one key-only domain, two selectors on one active domain and DMARC reports for two domains. Give a second operator report access only.

## US1 — Find and resume a domain

Open a mixed inventory, enter an existing domain with a case variation, resume setup and reload. Confirm the same progress, keys and activation state.

Expected outcome — Each distinct domain appears exactly once and resuming setup creates zero extra keys or routes.

## US2 — Maintain a selected domain

Select one of two domains, inspect its selector, route and report, rotate a test key through existing safeguards and run a check on an unregistered domain.

Expected outcome — All six sections retain the same domain and an ad hoc check creates zero domain records.

## Negative controls

Report data may be unavailable to a DKIM operator. A reports-only user retains the all-domain report list. Partial loading must show an unavailable source instead of suggesting a missing key.

Repeat with restricted credentials and a stale selection. Verify no protected response or unintended write. Check `crates/iris-api/tests/contract/onboarding.rs` and `frontend/e2e/admin-manage-sending-domains.spec.ts` actually ran. Reject skips of required fixtures. Inspect audit and logs for secret leakage. Destroy only the disposable fixtures after recording results.


## Fixture details

- `pending.test` has unfinished setup. `active.test` has two DKIM selectors and a periodic health result. `zz-legacy.test` has one DKIM key and no wizard record. The source fixtures place the legacy domain beyond page one.
- The browser resumes the existing wizard using an uppercase input and verifies it sends no create request. It starts a scoped rotation, follows the selected selector to the manual DNS checker and checks `unregistered.test` without creating a domain.
- The report fixture verifies that a reports-only account gets the all-domain list and does not request restricted inventories. The real database test scopes `Example.Test.` across mixed-case, subdomain and unrelated records before applying the page limit.
- Test fetches and DNS results use controlled fixtures. The domain inventory reads the complete existing onboarding, DKIM and health responses, then paginates the combined list.

## Rollback

Deploy the previous frontend bundle and server together if a rollback is needed. There is no migration. Existing setup records, DKIM keys, routing rules and reports remain usable through the legacy pages. Verify the setup list, a DKIM record and the unscoped report list after rollback.

## Verification results

- 278 frontend tests and 16 authenticated Chromium tests passed. The domain inventory and legacy bookmarks worked, including the key-only domain on page two.
- The scoped DMARC contract passed with real PostgreSQL and separate mail and DKIM permissions. The onboarding contracts retained idempotent setup, redaction and per-step authorization.
- Both Rust runs passed 1,331 tests with 29 ignored. Rust formatting, Clippy, policy byte comparisons, the production build and ESLint passed.
- Workspace line coverage was 80.75%, with iris-api at 94.00%. The same five crates recorded in 043 remain below their 80% target. No schema migration was required.
