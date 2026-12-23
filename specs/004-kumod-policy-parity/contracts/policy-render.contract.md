# Contract: Generated Policy Render (determinism & gating)

The primary external contract of this feature is the **generated kumod Lua policy**. These are the
invariants the render MUST satisfy, verified by `crates/iris-policy/tests/` (golden, determinism, lint)
plus new per-feature render tests. "Config absent" means the relevant `ResolvedGlobalSettings` field is at
its empty/off default.

## C1 — Byte-identical default (FR-050, SC-010)

- GIVEN a snapshot with none of the new features configured
- WHEN the policy is rendered
- THEN the output is byte-identical to the pre-feature render (existing golden test passes unchanged).

## C2 — Deterministic & lint-clean for every config (FR-051)

- GIVEN any valid snapshot (any combination of the new features)
- WHEN rendered twice
- THEN both outputs are identical, AND the output passes `iris-policy` lint (`rendered.is_valid()`).

## C3 — VERP block (US1)

- WHEN `VerpSettings.enabled`: the hook rewrites the envelope sender to `b+<hmac16>.<msgid>@<bounce_domain>`
  for outbound/relay mail only (guarded by the inbound-route marker), using the configured secret; AND the
  listener accepts every configured bounce domain and routes `b+...` mail to the bounce catcher.
- WHEN absent: no VERP code and no extra accepted domains are emitted.

## C4 — Throttle / pin / shaping / tuning blocks (US2)

- Cluster-wide throttles emit ONLY when clustering + redis configured; single-node render carries no
  shared-throttle code.
- Source pinning emits only for pools with `pin_source_by_message` AND ≥2 sources.
- Shaping/warmup and path tuning emit only their configured entries; unset timeouts fall back to the
  documented defaults (defaults emitted as literals so behavior is explicit and deterministic).

## C5 — Log transport (US3)

- WHEN `LogTransport.mode = redis_stream`: the log hook writes records to the configured stream
  (`iris.mail.events` by default) via the cluster redis connection, producing the SAME record fields the
  `log-stream` consumer expects.
- WHEN `mode = http` (default): the existing HTTP-POST log hook is rendered unchanged.

## C6 — Inbound delivery (US4)

- WHEN an inbound route has `action = maildir`/`webhook`: `get_queue_config` returns a `custom_lua`
  protocol that performs that delivery; address-match routes take precedence over domain-match.
- WHEN no delivery action: unchanged (classification only), and non-matching mail is unchanged.

## C7 — Scan enrichment (US5)

- WHEN a route has scanning on with `add_headers`: the rendered policy adds the spam headers per verdict
  and writes a result row to the review stream; any scanner error path is fail-open (no reject/drop).

## C8 — Secret indirection (FR-008/032, SC-011)

- No VERP secret, webhook secret, or DKIM private key ever appears as a literal in the rendered policy or
  in the cluster-published snapshot. Secrets are referenced by path/handle and injected at render time
  only; grep of the rendered output and the snapshot for known secret material finds nothing.
