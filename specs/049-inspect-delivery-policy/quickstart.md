# Validation guide — Effective delivery policy lookup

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

Baseline `cafec3e` includes the 048 limits inspector. The contract records the published revision and a pending TLS change. Its rule reads `X-Class` with value `bulk`. Group `one` uses TEST-NET sources `a` and `b` with weights 3 and 1, and group `two` is the fallback. The browser fixture intercepts every simulator request and uses source ID ending in `0049`, a synthetic `fixture.test` address, and viewer role `routing:read`.

## US1 — Explain one destination

Simulate default routing, a header condition with and without the header and a weighted group. Check possible sources and excluded choices.

Expected outcome — All four cases agree with existing simulation fixtures and create zero outbound messages or configuration changes.

## US2 — Compare policy revisions

Compare two revisions with a TLS change and one unchanged route, then try a removed revision and a limited operator.

Expected outcome — The one known change is identified without extra changes and no restricted data appears in either result.

## Negative controls

A stored blueprint name alone cannot establish that it was applied. A deleted version or unobserved automation rate stays unavailable. Do not mix simulated and historical facts.

Repeat with restricted credentials and a stale selection. Verify no protected response or unintended write. Check `crates/iris-api/tests/contract/simulator.rs` and `frontend/e2e/admin-inspect-delivery-policy.spec.ts` actually ran. Reject skips of required fixtures. Inspect audit and logs for secret leakage. Destroy only the disposable fixtures after recording results.

## Operator workflow

1. Open **Inspect delivery policy** from Routing rules, Blueprints or Shaping. Use the existing simulator form to provide a recipient and any relevant sender, listener, client address, headers or optional VMTA.
2. Run one configuration or compare two. The result labels the rule or fallback, uncertain routing inputs, possible sources and their shares, and TLS and limit evidence. Selecting a source checks membership in the evaluated result.
3. Review the revision links and changes by source. Open any retained revision through its Simulate link in Configuration History. Current suppression evidence appears separately when authorized. **Current source limits** opens the 048 view for a selected VMTA. A missing retained revision produces an error and an explicit choice to use Active.
4. Save or open tests through the existing simulator controls.

## Rollback

Deploy the previous Iris frontend and server bundles together. No migration or policy reapply is required. Existing simulator tests remain available.

## Validation evidence

- SC-001 passed in Chromium and the real-storage contract. The weighted group offered 75% and 25% shares. An explicit header confirmed the rule. An omitted header qualified the fallback. Selecting an excluded VMTA did not change the route.
- SC-002 passed in Chromium and the real-storage contract. Identical envelopes evaluated a retained and pending revision with a TLS change and an unchanged route. A pruned revision returned 404 and the browser offered an explicit recovery. Editing inputs discarded the obsolete evaluation.
- SC-003 passed in Chromium and the real-storage contract. History, named-node details, inbound destination and current suppression access followed existing permissions. Proxies in the inspection response exposed presence only. Inspections did not add audit entries or configuration versions. Saved tests still worked.
- All 292 frontend tests and 28 Chromium tests passed. The frontend build, ESLint, Rust formatting and workspace Clippy passed.
- The normal and final instrumented Rust workspace runs passed 1,346 tests each, with 29 existing infrastructure-dependent tests ignored. Policy bytes matched the existing warm-up fixture. Workspace line coverage was 81.02%, with iris-api at 94.28% and iris-simulator at 93.07%. No crate regressed from 048. Five existing crates remain below 80%.
