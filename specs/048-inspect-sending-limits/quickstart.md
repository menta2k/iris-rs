# Validation guide — Effective sending limits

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

Baseline `6b257e5` includes the 047 workflow and the simulator and VMTA fixes. The browser fixture uses VMTA ID ending in `0048` at `192.0.2.48`. The real-storage fixture creates VMTA `limit-source` with a 120-message first day and nodes `edge-a` and `edge-b`. The latter remains in maintenance throughout the adoption sequence. The browser fixture shows a 17-connection cap. The storage contract publishes through the regular apply handler and verifies the 32-connection local default for a shared policy. Valkey degradation comes from the harness state. Neither fixture reaches a running mail server.

## US1 — Explain the current restriction

Inspect a VMTA with a daily allowance, hourly rate and connection cap. Remove counter evidence and check that remaining capacity becomes unknown.

Expected outcome — Every displayed limit has a unit, origin and timestamp or explicit unavailable reason. Zero fabricated remaining counts.

## US2 — Explain cluster disagreement

Toggle sharing in a two-node fixture. Inspect before apply, after one adopts, after both adopt and during loss of counter access. Confirm no change to mail handling.

Expected outcome — All four stages agree with the existing allocation calculation and identify incomplete evidence.

## Negative controls

A stale reading must never imply unlimited capacity. An inactive source, no schedule and exhausted allowance are distinct. Inspection cannot restart a node or consume quota.

Repeat with restricted credentials and a stale selection. Verify no protected response or unintended write. Check `crates/iris-api/tests/contract/warmup.rs` and `frontend/e2e/admin-inspect-sending-limits.spec.ts` actually ran. Reject skips of required fixtures. Inspect audit and logs for secret leakage. Destroy only the disposable fixtures after recording results.

## Operator workflow

Open the VMTA in **Mail flow → VMTAs & IPs → IP health**. **Effective sending limits** shows the saved allowance, calculated refill and burst, and connection policy alongside recorded policy evidence. The refill in messages per hour converts the daily refill from the worker. Connections are a separate constraint. The source does not expose a live token-bucket balance, so used and remaining capacity are unknown.

Select a node when granted cluster read access. Refresh to see newly adopted snapshots, including maintenance nodes. **Deployment status** opens the rollout view. Snapshot evidence covers recorded configuration. The inspector does not read or consume a mail quota.

## Rollback

Deploy the previous Iris frontend and server bundles together. No migration or policy reapply is required. Verify that source details and the existing warm-up controls still open.

## Validation evidence

- SC-001 passed in Chromium and the real-storage contract. The source view listed each measure with its unit and origin and showed an observation time. No counter balance was fabricated.
- SC-002 passed in Chromium and the real-storage contract. The fixture published a split version, saved sharing, published the shared version, and advanced one node at a time. Both nodes were counted while one was in maintenance. Unknown or degraded evidence remained distinct from the recorded allocation.
- SC-003 passed in Chromium and the real-storage contract. Missing sources and denied named-node inspection returned typed errors. No inspection mutated quota or config, and the response omitted the fixture's private Valkey diagnostic.
- All 289 frontend tests and 25 Chromium tests passed. The frontend build, ESLint, Rust formatting and workspace Clippy passed.
- The normal and instrumented Rust workspace runs each passed 1,344 tests, with 29 existing infrastructure-dependent tests ignored. Policy bytes matched the existing warm-up fixture. The focused adoption test covered the registry fallback. Workspace line coverage was 80.94%, with iris-api at 94.19% and iris-core at 96.30%. No crate regressed from 047. Five existing crates remain below 80%.
