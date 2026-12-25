# Phase 1 Data Model: kumod Policy Parity & Mass-Mailing Throughput

Value types and config entities introduced or extended. All config types are immutable, serde-derived,
and constructor-validated (Principle II). Field constraints below are canonical and cited by tasks.md.
Secrets are referenced by id/handle here; their plaintext lives only in `iris-secrets` storage.

## VerpSettings (new; in `iris-config::global`, resolved into snapshot `ResolvedGlobalSettings`)

| Field | Type | Constraints |
|-------|------|-------------|
| `enabled` | bool | default `false`; when false, no VERP rewrite is rendered |
| `default_bounce_domain` | string | required when `enabled`; valid DNS domain; lowercased |
| `secret_ref` | secret handle | required when `enabled`; references an `iris-secrets` entry; never serialized in plaintext |
| `hmac_len` | u8 | default `16`; range 8–32 |

## BounceDomainMapping (new)

| Field | Type | Constraints |
|-------|------|-------------|
| `from_domain` | string | non-empty; valid DNS domain; lowercased; unique within the map |
| `bounce_domain` | string | non-empty; valid DNS domain; lowercased |

- The set of distinct `bounce_domain` values (plus `VerpSettings.default_bounce_domain`) is the list of
  domains the generated listener must accept (`relay_to`) and route to the bounce catcher.

## EgressLimit (new)

| Field | Type | Constraints |
|-------|------|-------------|
| `scope` | enum `{ domain, source }` | required |
| `key` | string | non-empty (the domain name or source name the limit applies to) |
| `max_rate` | rate string | e.g. `"100/s"`, `"5000/h"`; must parse to a positive rate |
| `cluster_wide` | bool | default `false`; when true and clustering+redis configured, enforced in aggregate across nodes |

## EgressPoolPinning (extends existing egress-pool config)

| Field | Type | Constraints |
|-------|------|-------------|
| `pin_source_by_message` | bool | default `false`; only meaningful when the pool has ≥2 sources |

- Pin function: stable weighted hash of the kumo message id → one source; single/unknown pool → unchanged.

## ShapingSettings (new)

| Field | Type | Constraints |
|-------|------|-------------|
| `enabled` | bool | default `false` |
| `base_rules_ref` | config handle | optional; base per-destination shaping rules |
| `warmup` | list<WarmupEntry> | optional |

### WarmupEntry

| Field | Type | Constraints |
|-------|------|-------------|
| `source` | string | non-empty source/IP identifier |
| `schedule` | list<(day:u32, max_volume:u64)> | non-empty; days ascending and unique; volumes non-negative |

## EgressPathTuning (new; sane overridable defaults)

| Field | Type | Constraints |
|-------|------|-------------|
| `max_connections_per_source` | u32 | optional; > 0 when set |
| `connect_timeout` / `greeting_timeout` / `mail_from_timeout` / `rcpt_to_timeout` / `data_timeout` / `idle_timeout` | duration string | optional; each must parse to a positive duration; documented defaults applied when unset |

## LogTransport (new; selects the mail-event log transport)

| Field | Type | Constraints |
|-------|------|-------------|
| `mode` | enum `{ http, redis_stream }` | default `http` (unchanged behavior) |
| `stream` | string | default `"iris.mail.events"`; used when `mode = redis_stream` |

- `redis_stream` reuses the cluster Redis connection; the `log-stream` worker's consumer group (`iris`) and
  record shape are unchanged (FR-021).

## InboundRouteDelivery (extends existing inbound-route config)

The existing inbound route (matched by exact address or domain, already setting `iris_route_kind` /
`iris_route_dest`) gains a delivery action:

| Field | Type | Constraints |
|-------|------|-------------|
| `action` | enum `{ maildir, webhook }` | required when a delivery is configured |
| `maildir_path` | templated string | required when `action = maildir`; may contain `local_part`/`domain` placeholders; must resolve to an absolute path; files/dirs written `0600`/`0700` |
| `webhook_url` | URL | required when `action = webhook`; http(s) absolute URL |
| `webhook_secret_ref` | secret handle | optional; references an `iris-secrets` entry; never serialized in plaintext |
| `match_kind` | enum `{ address, domain }` | existing; address matches take precedence over domain (FR-033) |

## ScanEnrichment (extends existing rspamd per-route config)

| Field | Type | Constraints |
|-------|------|-------------|
| `mode` | enum `{ off, tag, enforce }` | existing |
| `add_headers` | bool | default `true` when mode ≠ off; emits `X-Spam-Score`, `X-Rspamd-Action`, `X-Spam`/`X-Spam-Status` |
| `result_stream` | string | the review channel the rspamd ingestion already consumes; result row = {msgid, action, score, sorted symbols, reason} |

## Secrets (in `iris-secrets`; plaintext never leaves storage/materialized file)

| Entity | Used by | Rule |
|--------|---------|------|
| VERP secret | operator env `IRIS_VERP_SECRET` | NOT control-plane state: server-wide operator-set env var read by kumod (mint) and the dsn worker (verify); never held, rendered, or serialized (FR-008 revised) |
| Webhook signing secret | InboundRouteDelivery.webhook_secret_ref | AES-GCM encrypted at rest; never in snapshot/log/response (FR-032) |
| DKIM private key | existing | unchanged — encrypted at rest, materialized to local `0600` file, referenced by `key_path`; never inlined (FR-054) |

## Derived / runtime entities (not config)

- **BounceEvent** (runtime, in `iris-core::deliverability` / `iris-workers::dsn`): `{ msgid, recipient,
  classification }` produced after VERP verify + parse; a `classification_suppresses()` hard bounce feeds
  the suppression pipeline.
- **ResolvedGlobalSettings** (existing snapshot type): gains the resolved forms of VerpSettings, bounce
  domain list, egress limits, shaping, path tuning, log transport, and scan enrichment — all defaulting to
  empty/off so an unconfigured render is byte-identical (FR-050, SC-010).
