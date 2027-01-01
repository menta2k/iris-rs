# Validation guide — Bounce classification and suppression decisions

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

Use synthetic 452 mailbox full, 550 unknown recipient and sender-policy replies. Supply two recorded answers where a draft pattern changes only one. Include a mail-only and a suppression-only operator.

## US1 — Explain a refusal once

Try mailbox full, invalid mailbox and blocked sender examples from all three entry points. Compare outcomes under the same settings, then check counts and audit history.

Expected outcome — All nine runs agree by input and create zero suppressions, delivery attempts or counter changes.

## US2 — Review a recipient decision

Change a test rule, preview two known responses and cancel. Check historical decisions and an affected recipient. Verify a read-only user cannot change policy.

Expected outcome — The two-response fixture shows one changed classification and one unchanged result, with zero changes on cancel.

## Negative controls

An absent threshold, incomplete address history or unavailable cause is shown explicitly. Sender or infrastructure faults must retain existing recipient protection. Test input stays out of URLs and logs.

Repeat with restricted credentials and a stale selection. Verify no protected response or unintended write. Check `crates/iris-api/tests/contract/bounce_rules.rs` and `frontend/e2e/admin-explain-suppressions.spec.ts` actually ran. Reject skips of required fixtures. Inspect audit and logs for secret leakage. Destroy only the disposable fixtures after recording results.


## Fixture details

- The Chromium fixture tests mailbox full, invalid recipient and sender blocked replies from Bounces, Classification rules and Suppression policy. It captures all nine tester requests and checks that no rules or suppressions are written.
- The database preview fixture uses `preview-1` and `preview-2` as final failures and a third delivery as a negative control. A draft assigns one different cause. Both the mail-only and suppression-write-only roles get 403.
- The address fixture records a watched outcome for one address, a whole-domain suppression, and a decision for an unrelated address. The lookup excludes the unrelated address and shows no message evidence to the suppression-only account.

## Rollback

Deploy the previous Iris frontend and server bundles together. No migration or policy reapply is required. Existing rules, suppression decisions and recipient history remain in storage. Confirm that the old bounce tester and suppression lookup still load.

## Verification results

- 280 frontend tests and 19 Chromium tests passed. All nine combinations of reply and tester entry point agreed, with no rule or suppression writes.
- Full Rust and instrumented Rust suites passed 1,333 tests with 29 ignored. Five focused bounce-rule tests then passed, including validation, stale IDs and editing a draft in memory.
- Formatting, Clippy, policy byte comparisons, production build and ESLint passed. Workspace line coverage was 80.79%, with iris-api at 94.02%. The five crates below 80% in the 043 report remain below that target.
