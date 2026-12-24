# Contract: Configuration & REST surfaces

New/extended configuration for this feature. Config is validated at the boundary (FR-053) and any
management endpoint enforces server-side RBAC (FR-052). Exact JSON field names follow `iris-config`
serde conventions; shapes match `data-model.md`.

## CF1 — Global config (YAML + REST GET/PUT on existing global settings)

Adds optional blocks (all omittable; omission = feature off):

- `verp`: `{ enabled, default_bounce_domain, hmac_len }` (the HMAC key is operator-set env
  `IRIS_VERP_SECRET`, not an API field — FR-008)
- `bounce_domains`: list of `{ from_domain, bounce_domain }`
- `egress_limits`: list of `{ scope, key, max_rate, cluster_wide }`
- `shaping`: `{ enabled, base_rules_ref?, warmup: [ { source, schedule } ] }`
- `egress_path`: `{ max_connections_per_source?, *_timeout? }`
- `log_transport`: `{ mode: "http"|"redis_stream", stream? }`

**Validation**: domains are valid DNS names (lowercased); `max_rate`/timeouts parse to positive
rate/duration; `hmac_len` in 8–64; reject otherwise with a clear boundary error.

**RBAC**: read requires the existing settings-read permission; write requires settings-write. Secret
*values* are never returned.

## CF2 — Inbound route delivery (extends existing inbound-route config/endpoints)

Each inbound route may add:

- `action`: `"maildir"|"webhook"`
- `maildir_path` (when maildir): templated absolute path
- `webhook_url` (when webhook): absolute http(s) URL
- `webhook_secret` (optional, write-only): plaintext signing secret, encrypted at the boundary and
  never returned; omit on update to keep the stored secret

**Validation**: exactly one action's required fields present; path is absolute; URL parses; `address`
match precedence over `domain` is enforced at render (FR-033). **RBAC**: same as route management today.

## CF3 — Per-route scan enrichment (extends existing rspamd route config)

- `add_headers`: bool (default true when mode ≠ off)
- `result_stream`: the existing review channel name

**Validation**: `mode` ∈ {off,tag,enforce} (existing). **RBAC**: same as rspamd config today.

## CF4 — Secrets

- **VERP key**: not an API-managed secret. One server-wide value the operator sets as the
  `IRIS_VERP_SECRET` environment variable for kumod and the dsn worker; the control plane never holds
  or returns it (FR-008).
- **Webhook signing secrets**: per-route, submitted write-only on the inbound-route body, AES-GCM
  encrypted at rest, never returned, and materialized per node to kumod's env (SC-011, FR-032).

## CF5 — Backward compatibility

Every block above is optional. A config file with none of them parses and renders exactly as today
(SC-005, SC-010). Loading an existing (pre-feature) config is unaffected.
