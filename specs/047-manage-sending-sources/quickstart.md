# Validation guide — VMTA and sending IP management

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

The baseline is master commit `5d4f091` with Spec 046 merged. The Chromium fixture intercepts all sending-source and warm-up requests, including writes. It uses VMTA IDs ending in `0001` and `0002` at `192.0.2.47`, disabled VMTA `0003`, assigned schedule `0004`, and legacy unassigned schedule `0005`. Primary and Sibling groups each contain one VMTA. The default route and Primary rule reference the Primary group. The real-service contract uses the same relationships with database-generated IDs and separate owner, VMTA reader and mail reader tokens.

## US1 — Identify the correct source

Create two identities sharing an address, a disabled identity and an orphan schedule. Select each and compare its groups and dependent routes before cancelling a disable.

Expected outcome — All four fixture entries remain reachable and zero actions target the other identity.

## US2 — Manage one schedule

Pause and resume an eligible test schedule, inspect its history from both entry points and try the same action as a viewer.

Expected outcome — The relevant schedule opens in one action and both views agree after each successful change.

## Negative controls

A removed source, null assignment or changed schedule blocks stale actions. A VMTA name or shared IP alone cannot authorize an edit.

Repeat with restricted credentials and a stale selection. Verify no protected response or unintended write. Check `crates/iris-api/tests/contract/warmup.rs` and `frontend/e2e/admin-manage-sending-sources.spec.ts` actually ran. Reject skips of required fixtures. Inspect audit and logs for secret leakage. Destroy only the disposable fixtures after recording results.

## Operator workflow

1. Open VMTAs & IPs and choose **Source details** on a VMTA row. The four tabs retain that identity. **All VMTAs**, **All groups**, **All sending IPs** and **All warm-ups** clear their respective scopes.
2. Review group membership, routing dependencies and provider counts. **Message activity** filters Message Search to the selected source. In **VMTA configuration**, clearing **Enabled** and saving opens the dependency confirmation before writing.
3. On source detail, use the Warm-up control row to edit, start, pause, resume, inspect history or delete an eligible schedule. **Open in Warm-up** opens the same schedule in its list. The global list retains legacy unassigned schedules.
4. If another session changes the schedule, review the refreshed entry before retrying. Viewers can open history and cannot change the schedule.

## Rollback

Deploy the previous Iris frontend and server bundles together. No migration or policy reapply is required. Existing VMTAs, group memberships, warm-up schedules and history remain in storage. Confirm that the original IP detail and Warm-up list open.

## Validation evidence

- SC-001 passed in Chromium. VMTA A and B sharing the same IP showed separate groups and routing dependencies. Cancelling disable sent no update. The disabled source and unassigned schedule were reachable.
- SC-002 passed in Chromium and the real-storage contract. IP detail and the Warm-up list used the same pause, resume and history controls. Valid actions recorded the actor and used fresh schedule revisions.
- SC-003 passed in Chromium and the real-storage contract. Direct restricted access, absent VMTAs and stale assignments were handled without an unintended write. Restricted routing access produced an incomplete dependency notice. The detail view excluded the fixture proxy setting.
- All 287 frontend tests and 23 Chromium tests passed. The frontend build, ESLint, Rust formatting and workspace Clippy passed. The policy test compared the rendered policy byte-for-byte with `without_warmup.lua`.
- The normal and instrumented Rust workspace runs each passed 1,336 tests, with 29 existing infrastructure-dependent tests ignored. Workspace line coverage was 80.81%, with iris-api at 94.05%. No crate regressed from 046. The existing crates below 80% are iris, iris-acme, iris-llm, iris-monitoring and iris-redis.
