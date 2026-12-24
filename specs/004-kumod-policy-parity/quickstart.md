# Quickstart & Validation: kumod Policy Parity & Mass-Mailing Throughput

Runnable validation scenarios proving each story end to end. Unit/render tests run with `cargo test`;
live scenarios extend the existing harnesses (`tests/e2e-mail/run.sh`, `tests/e2e-cluster/*.sh`) against
real kumod + Valkey. See [data-model.md](./data-model.md) and [contracts/](./contracts/) for shapes.

## Prerequisites

- Rust toolchain per `rust-toolchain.toml`; `cargo` available.
- For live scenarios: the e2e harness prerequisites (kumod, Valkey/Redis, Postgres) as used by the current
  `tests/e2e-mail` and `tests/e2e-cluster` suites.

## Fast gate (no live infra) — determinism, lint, render

```bash
cargo test -p iris-policy        # golden (byte-identical default), determinism, lint, + new render tests
cargo test -p iris-core          # VERP encode↔verify round-trip, bounce classification, source-pin stability
cargo test -p iris-config        # config validation (domains, rates, timeouts, required-when rules)
cargo clippy --workspace
```

Expected: golden/determinism unchanged (SC-010, C1/C2); new render tests show each feature emits only when
configured; VERP verify rejects a tampered authenticator (SC-002).

## US1 — VERP bounce → auto-suppress (live, in `tests/e2e-mail`)

1. Configure `verp.enabled` + a `default_bounce_domain` and a `bounce_domains` mapping; set the same
   `IRIS_VERP_SECRET` env var in both kumod's and the iris dsn worker's environment (operator-set, FR-008).
2. Inject a message; confirm the envelope return-path is `b+<hmac16>.<msgid>@<bounce_domain>`.
3. Force the downstream to emit an asynchronous 5xx bounce to that return-path.
4. Confirm the bounce is accepted on the bounce domain, verified, correlated to `<msgid>`, and the
   recipient becomes suppressed.
5. Resend to that recipient → rejected by the existing suppression gate (`550 ... recipient is suppressed`).
6. Negative: deliver a forged `b+<wrong>.<msgid>@<bounce_domain>` → no suppression (SC-002).

**Pass**: SC-001 and SC-002 hold.

## US2 — Mass-mailing throughput (live, in `tests/e2e-cluster`)

1. **Cluster-wide throttle**: on a ≥2-node cluster, set a per-domain `max_rate` with `cluster_wide: true`;
   drive send from all nodes to one domain; measure aggregate rate ≤ cap (not cap×nodes). (SC-003)
2. **Single-node unchanged**: same config on one node → behavior matches pre-feature baseline. (SC-005)
3. **Egress pin**: pool with ≥2 sources, `pin_source_by_message: true`; send one message, force ≥3
   retries; assert the same source IP on every attempt. (SC-004)
4. **Warmup/limits** (render + spot-check): warmup schedule and path tuning appear in the rendered policy
   and kumod accepts the config.

**Pass**: SC-003, SC-004, SC-005 hold.

## US3 — Redis-direct log transport (live, in `tests/e2e-mail` or `e2e-cluster`)

1. Set `log_transport.mode: redis_stream`.
2. Send a batch; confirm every expected mail event (reception/delivery/bounce) appears in mail records via
   the existing `log-stream` consumer, with identical fields to the HTTP transport.
3. Confirm no extra HTTP POST per record occurs (records arrive straight on `iris.mail.events`).

**Pass**: SC-009 holds; switching back to `mode: http` still works (C5, FR-022).

## US4 — Inbound maildir + webhook (live, in `tests/e2e-mail`)

1. Configure one `maildir` route and one `webhook` route (with a signing secret).
2. Send to the maildir address → assert a file exists at the templated path with `0600` perms and the raw
   message as contents.
3. Send to the webhook address → assert the endpoint receives a `message/rfc822` POST whose signature
   verifies with the route secret; make it return non-2xx once → assert a retry.
4. Address-match vs domain-match precedence: a recipient matching both resolves to the address route.

**Pass**: SC-006 and FR-033 hold.

## US5 — rspamd scan enrichment (live, in `tests/e2e-mail`)

1. Route with scanning on + `add_headers`; send a message → assert `X-Spam-Score`/`X-Rspamd-Action`/
   `X-Spam*` headers reflect the verdict and exactly one result row is written to the review stream.
2. Make rspamd unreachable → assert the message still delivers untouched (fail-open). (SC-007)

**Pass**: SC-007 and SC-008 hold.

## Secret safety (cross-cutting, SC-011)

- After any of the above, grep the rendered policy, the published config snapshot, logs, and API responses
  for the known VERP/webhook secret material → zero matches (C8).
