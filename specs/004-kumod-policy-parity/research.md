# Phase 0 Research: kumod Policy Parity & Mass-Mailing Throughput

All decisions below resolve the Technical Context and are grounded in the Go iris policy (the parity
reference), the existing iris-rs code, and the KumoMTA Lua API. No open NEEDS CLARIFICATION remain.

## D1 — VERP return-path format and authenticator (US1)

- **Decision**: Rewrite envelope sender to `b+<hmac16>.<msgid>@<bounce_domain>`, where `<hmac16>` is the
  first 16 chars of a hex HMAC-SHA256 over the kumo message id keyed by a server VERP secret, and
  `<msgid>` is the kumo message id. On bounce receipt, recompute the HMAC over the embedded msgid and
  compare in constant time before correlating.
- **Rationale**: Matches the Go original's scheme exactly (parity), is self-contained (no state table to
  look up — the message id is in the address), and the keyed authenticator makes forged return-paths
  non-correlatable (SC-002). iris-rs already has `decode_verp()` in `iris-core::deliverability` and a DSN
  ingest that accepts a `verp` parameter, so the correlation side is partly built — this aligns the decode
  with the HMAC format and adds encode/verify.
- **Alternatives considered**: (a) random token + DB lookup — rejected: adds a write per message and a
  lookup per bounce, worse at mass-mailing scale, and needs GC. (b) unsigned `msgid@bounce_domain` —
  rejected: trivially forgeable, would let anyone trigger suppressions (fails SC-002).

## D2 — Bounce domain acceptance in the generated policy (US1)

- **Decision**: Render the configured bounce domain(s) into the listener `relay_to`/domain config so kumod
  accepts inbound mail to them, and route that mail (recognized by the `b+...` local-part pattern) to the
  existing DSN/bounce ingest path (`iris-workers::dsn`) rather than relaying it onward.
- **Rationale**: kumod only accepts and routes mail for domains it's told to; the bounce catcher must be a
  real accepted domain. Reuses the existing DSN ingest + suppression feed.
- **Alternatives**: separate dedicated listener — rejected as unnecessary; the existing listener with an
  added relay domain is simpler and parity-consistent.

## D3 — Cluster-wide egress throttles (US2)

- **Decision**: Use KumoMTA's distributed-throttle mechanism backed by the cluster's Redis/Valkey, emitted
  into the policy only when clustering + redis are configured. Per-domain and per-source limits become
  shared throttles keyed so all nodes decrement the same budget.
- **Rationale**: This is exactly what the Go version does and the only way to make an N-node cluster honor
  a single aggregate cap (SC-003). The cluster already has a shared Redis/Valkey, so no new dependency.
- **Alternatives**: divide the cap by node count locally — rejected: brittle under node churn and uneven
  load, and still bursts when nodes miscount membership.

## D4 — Stable egress-source pinning (US2)

- **Decision**: When a pool has multiple sources, pick one by a stable weighted hash of the message id
  (same input every retry) instead of letting kumod re-pick per attempt. Single/unknown pools unchanged.
- **Rationale**: Keeps a message on one IP across retries for reputation consistency (SC-004); the message
  id is stable and already available in the hook. Weighted so source weights are still honored across the
  message population.
- **Alternatives**: sticky by recipient or by domain — rejected: coarser, and the Go precedent pins by
  message id.

## D5 — Traffic shaping + IP warmup, connection limits, timeouts (US2)

- **Decision**: Adopt KumoMTA's shaping automation (base shaping rules + per-IP warmup overrides) and
  render per-source max-connections and egress path timeouts (connect/greeting/mail_from/rcpt_to/data/idle)
  with sane overridable defaults. All emitted only when configured.
- **Rationale**: Standard KumoMTA deliverability tooling; matches Go. Defaults keep behavior sane without
  forcing operators to specify everything.
- **Alternatives**: hand-rolled ramp logic — rejected: reinvents a maintained engine feature.

## D6 — Low-overhead log transport: redis-direct XADD (US3)

- **Decision**: Add a log-hook transport that writes each mail-event record directly to the shared
  `iris.mail.events` Redis stream (the stream the `log-stream` worker already consumes via consumer group
  `iris`), selectable via config; HTTP-POST transport remains the default/fallback.
- **Rationale**: The consumer already drains that stream, so a direct XADD removes the per-record HTTP POST
  **and** the intermediate bridge hop, with zero change to ingestion meaning (FR-021, SC-009). Confirmed by
  inspecting `iris-workers/src/log_stream.rs` (reads the stream via consumer group) and `main.rs`
  (`iris_redis::streams::backlog(.., "iris.mail.events", "iris", ..)`). Logging is already non-blocking via
  kumo's log-hook queue, so this is pure overhead reduction, not a correctness change.
- **Alternatives**: keep HTTP only — rejected per the operator's throughput requirement. Replace HTTP
  entirely — rejected: keep it as a fallback so deployments without direct redis reach still work (FR-022).

## D7 — Inbound maildir + webhook delivery (US4)

- **Decision**: Implement delivery in `get_queue_config` via kumod `custom_lua` protocol constructors:
  maildir writes the raw message to a templated path (local_part/domain placeholders) with `0600`/`0700`
  modes; webhook POSTs `message/rfc822` to the configured URL with an optional HMAC-SHA256 signature header
  from a per-route secret, mapping the HTTP response to an SMTP-style status so non-2xx retries. Route
  lookup prefers exact recipient address, then domain.
- **Rationale**: iris-rs already classifies inbound routes (sets `iris_route_kind`/`iris_route_dest`) but
  `get_queue_config` ignores them — this wires the classification to real delivery, matching Go.
- **Alternatives**: deliver via an external relay — rejected: maildir/webhook are the hosting use cases the
  routes exist for.

## D8 — rspamd scan enrichment (US5)

- **Decision**: Send From/Rcpt/Deliver-To on the `/checkv2` probe; add `X-Spam-Score`, `X-Rspamd-Action`,
  and `X-Spam`/`X-Spam-Status` per verdict and route mode; stream a result row (msgid, action, score,
  sorted symbol names, reason) to the review channel the rspamd ingestion already consumes; fail open on
  any scanner/transport error.
- **Rationale**: Per-route modes (off/tag/enforce) already exist; this is the Go version's richer signal.
  Fail-open is a hard rule — a scanner outage must never block mail (SC-007).
- **Alternatives**: fail-closed on scanner error — rejected: unacceptable mail-flow risk.

## D9 — Secret handling for VERP + webhook secrets (US1/US4)

- **Decision**: Store both as AES-GCM-encrypted secrets in Postgres via `iris-secrets`, materialized/used
  the same way existing secrets are; never render them into the cluster-published config snapshot, logs,
  or API responses. The policy references them by the already-established indirection (runtime injection at
  render, like `log_hook_url`/suppression redis), not by inlining.
- **Rationale**: Satisfies Principle VIII and FR-008/032/SC-011; reuses the proven secret path.
- **Alternatives**: inline in policy — rejected for the same reason DKIM inlining is rejected (would place
  secrets in the published snapshot and on disk in cleartext).

## D10 — DKIM keys stay out of the policy (constraint, not a change)

- **Decision**: No change — DKIM private keys remain encrypted in PG and materialized to a local `0600`
  key file per node, referenced by `key_path` in the template (already the case).
- **Rationale**: Inlining would put plaintext keys in the cluster-published snapshot and on every node's
  disk. The existing design already guarantees every node has the key, more securely. Recorded as FR-054 /
  Out of Scope.

## D11 — Determinism & gating strategy (all stories)

- **Decision**: Every new template block is wrapped so it emits nothing unless its config is present
  (mirroring the just-shipped `{%- if global.suppression_redis_url %}` gate), and whitespace control is
  verified against the golden tests. New render-context fields default to empty/false.
- **Rationale**: Guarantees the default render stays byte-identical (SC-010, FR-050/051) and the lint gate
  keeps passing.
- **Alternatives**: always-emit with empty values — rejected: changes the golden output and risks invalid
  Lua when values are absent.
