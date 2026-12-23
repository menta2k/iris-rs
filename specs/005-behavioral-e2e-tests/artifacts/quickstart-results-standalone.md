# Quickstart results — standalone pass (spec 005 T044)

Run against the real `tests/e2e-mail` compose stack (`E2E_PROVIDER=compose`), kumod
`2026.12.14`, on 2026-12-23.

Command:

```bash
E2E_PROVIDER=compose E2E_ATTACH=1 E2E_SCAN=1 E2E_SMTP_AUTH=1 \
  cargo test -p e2e-behavior --test standalone
```

Result: **14 passed, 3 skipped, 0 failed** (202s).

| Scenario | Story | Outcome |
|----------|-------|---------|
| provider-contract | meta | pass |
| capability-skip | US5 | pass |
| config-load-checksum | US1 | pass |
| listener-bind-tls-auth | US1 | pass (SMTP AUTH over TLS) |
| routing-egress-pin | US1 | pass |
| vmta-ehlo-proxy-tls | US1 | pass |
| dkim-sign-verify | US1 | skipped — needs `DkimSigner` (`E2E_DKIM`) |
| per-domain-tls | US1 | pass |
| verp-rewrite | US2 | skipped — needs `VerpEnabled` (`E2E_VERP`) |
| verp-bounce-suppress | US2 | pass |
| bounce-rules-action | US2 | pass |
| inbound-maildir | US3 | pass |
| inbound-webhook-signed | US3 | pass (signed + retried) |
| rspamd-enrich | US3 | pass |
| rspamd-fail-open | US3 | skipped — needs `FailOpenScan` (`E2E_FAILOPEN`) |
| reload-no-drop | US4 | pass |
| restart-reapply | US4 | pass |

The 3 skips are correct capability gating (FR-027), not failures: each needs an opt-in
capability the default stack does not advertise. With `E2E_DKIM`/`E2E_VERP`/`E2E_FAILOPEN`
set against a stack that satisfies them, those run too.

## Sample DiagnosticBundle

`sample-diagnostic-bundle.txt` in this directory is a real bundle captured from the live
stack via the compose provider's `capture_diagnostics` (the same path the runner appends
to a failed scenario's message, FR-031). It carries the loaded kumod policy, recent kumod
log lines, and the iris applied-config summary (checksum + epoch), with registered secrets
redacted. No plaintext secret (DKIM key, SMTP-AUTH password, webhook secret) appears in it.

## Cluster pass

Pending the cluster stack (T034). The cluster scenarios (T035–T039) and this quickstart's
cluster half run once `tests/e2e-cluster` is stood up and the `Cluster(n)` provider lands.
