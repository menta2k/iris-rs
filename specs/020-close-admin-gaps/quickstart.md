# Validation guide

Run after implementation from the repository root with stable Rust, Node/npm, Docker Compose and Chromium. Use isolated test storage and disposable users. Match the repository CI database defaults below only for the local Compose stack.

```bash
docker compose -p iris020 -f deploy/compose/docker-compose.yml up -d --wait
export IRIS_TEST_DATABASE_URL='postgres://iris:iris@localhost:5432/iris?sslmode=disable'
export IRIS_TEST_REDIS_URL='redis://127.0.0.1:6379'
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
(cd frontend && npm ci && npm run lint && npm test && npm run build)
```

Check test output for skipped storage suites. Expect green repository, HTTP and UI tests. For browser tests use a running isolated Iris stub stack with simulated notifications. Set IRIS_E2E_BASE_URL, IRIS_E2E_EMAIL and IRIS_E2E_PASSWORD to its URL and disposable owner credentials through your test environment. Storage alone does not serve the application.

```bash
cd frontend
npx playwright install chromium
IRIS_E2E_RUN=1 npm run e2e -- admin- --workers=1
```

| Story | Validation and expected result |
| --- | --- |
| US1 | Use separate user and reader fixtures. Exercise personal change, reset, role replacement, rotations, disable, enable and deletion. Check fresh access, 403, final-owner 409, empty-password rejection and audit redaction. |
| US2 | Seed 125 records per [list](contracts/admin.md), including tied times and a unique literal containing % and _. Verify 50/50/25, exact filtered totals, no duplicates, empty-page correction, safe audit detail and reversed request order. |
| US3 | Seed twice, toggle signing, cancel then confirm each deletion. Inspect preview and active version separately. Expect zero second additions and explicit processor unavailability. |
| US4 | Open a probe containing markup, another with null raw content and a multi-source report. Check inert text, selection identity and global counts. Save monitor thresholds with an unknown key. Verify it survives reload. Exercise four delivery outcomes using test doubles. |
| US5 | Disconnect the feed, insert a matching record, restore connectivity and check catch-up within 35 seconds. Verify one reader and no retries after denial, stop or navigation. |
| FR-011 | Run negative fixture variants independently for missing actions, changed method, required input, response field and page total. Each malformed variant must be rejected. |

Review coverage against the previous baseline and the 80% floor. Record UI results, audit checks and security review without credentials or raw messages. Stop local dependencies with `docker compose -p iris020 -f deploy/compose/docker-compose.yml down` from the root.

## Implementation baseline

At dd84867 the frontend passed 151 tests across 26 files. The API contract target listed 161 tests. Five user contract tests passed against isolated TimescaleDB. Redis and PostgreSQL were reachable on loopback ports 16379 and 15432. No prior measured coverage artifact was present in the checkout.

## Local verification on 2026-12-27

The development run used disposable TimescaleDB and Redis on loopback ports
15432 and 16379. Each repository and API test used a migrated schema. The
browser run used a separate empty database, the stub server and Chromium.
Run the same browser gate after `cargo build -p iris` and the frontend install
with `bash scripts/admin-browser.sh` from the repository root. Supply the two
test URLs above pointing at **fresh disposable storage**. The script generates
bootstrap credentials, starts both servers on loopback and stops them on exit.
It leaves the database in place. Use a new database for each run.

- The frontend passed 179 tests in 33 files, lint and the production build.
  Chromium passed all five admin suites. The recovery test used a transient
  503 and a simulated matching record with the real SSE endpoint on recovery.
- The API checks compare 33 operations with served OpenAPI. Negative cases
  cover missing operations, method changes, required fields, response types
  and pagination totals. The router tests cover denied access and the
  last-owner conflict. Notification tests use a fake receiver for real-mode
  outcomes. The browser stack uses simulated integrations.
- Audit review checked password, rotation and monitor actions. Probe markup
  renders as text. The stream admits mail readers and filters service-control
  messages. Session claims persist until expiry, including after role edits.
  Admin Playwright projects disable traces, screenshots and video.
- The query-plan test ran EXPLAIN ANALYZE with buffers on the nine count and
  nine page queries using 12,500 parent rows per list. Individual counts took
  15.9–33.5 ms and pages took 14.3–32.6 ms. Substring filters used sequential
  scans on several tables, including DMARC reports. Some ordered pages used
  index scans. These timings describe local fixtures only. Repeat the test
  at deployment scale before setting latency expectations.
- `cargo llvm-cov --workspace --summary-only --no-fail-fast` measured 83.88%
  line coverage (21,649 of 25,808 lines), above the 80% target. This run began
  before the final user transaction cleanup and notification audit refactor.
  There was no measured checkout baseline to calculate a delta. The first
  run required releasing two idle test transactions. Rejected role edits now
  await rollback. The subsequent clean run passed all 177 API contracts,
  including the last-owner test, without manual cleanup.
- Keep the browser server out of the Rust test database. With both sharing
  one database, an existing retention test resolved a renamed fixture table
  through the application's public schema. CI now creates a separate browser
  database to avoid this fallback.
- Final clean workspace run with fresh loopback storage on 15433 and 16380
  passed 930 tests with zero failures. The 28 ignored live infrastructure,
  cluster and benchmark cases are outside the admin suite. The retention
  test passed. Rust formatting and workspace Clippy passed.
