# Phase 1 Data Model: iris-rs

Entities from the spec mapped to PostgreSQL/TimescaleDB storage. **Config entities** are ordinary
relational tables (the desired state the policy renderer reads). **Event entities** are TimescaleDB
hypertables (time-series the workers write and the UI/dashboard read). The suppression list is a Redis
write-through cache mirrored to a durable table. Names mirror the original iris schema where practical to
preserve behavior; the data model MAY be restructured but MUST remain behaviorally equivalent.

Conventions: every table has `id` (uuid or bigserial), `created_at`, `updated_at` unless noted;
soft-enable via `enabled`/`active` booleans where the original has them; all secret columns store
AES-GCM ciphertext (never plaintext) and are never serialized to API responses.

## Identity, access & audit (config)

- **users** — `email` (unique), `password_hash` (argon2id), `enabled`, `mfa_secret` (encrypted, nullable),
  `mfa_enrolled`, `mfa_confirmed`. Relationship: M:N `roles` via `user_roles`.
- **roles** — `name` (unique), `description`, `builtin` (bool). Built-ins seeded: `owner`, `operator`,
  `security_admin`, `viewer`.
- **permissions** — enumerated in code (not a table): the `Permission` set from the constitution/spec
  (`vmta:*`, `routing:*`, `mail:*`, `queue:*`, `service:control`, `worker-logs:read`, `dkim:*`,
  `suppression:*`, `webhook:*`, `rspamd:read`, `user:*`, `audit:read`, `dashboard:read`, `settings:*`,
  `injection:*`, `monitoring:*`, `*`). Stored as `role_permissions(role_id, permission text)`.
- **user_roles** — (`user_id`, `role_id`).
- **audit_entries** *(hypertable, time key = `occurred_at`)* — `actor_user_id`, `actor_email`, `action`,
  `target_type`, `target_id`, `status` (success/failure), `detail` (jsonb), `request_id`.
- Session: **not stored** (signed stateless token). `session_token_secret` comes from config/env.

**Validation/transitions**: last-owner safety (cannot disable/delete the only owner); MFA confirm requires
a prior enroll; bootstrap owner only when `users` is empty.

## Outbound configuration (config)

- **listeners** — `name`, `kind` (inbound-MX | submission), `bind`/`port`, `relay_allowlist` (cidr[]),
  `role`, `tls_*`, `enabled`. (init-block-affecting.)
- **vmtas** — `name`, `ip_address`, `ehlo_domain`, `tls_mode` (per `0062_vmta_tls_mode`),
  `egress_identity` (per `0027_vmta_egress_identity`), `enabled`.
- **vmta_groups** — `name`, `enabled`; **vmta_group_members** — (`group_id`, `vmta_id`, `weight`).
- **routing_rules** — `priority`, `match_header`/`match_conditions` (jsonb, per
  `0005`/`0054`), `match_recipient`, `match_sender_ip` (per `0013`), `mailclass`, `egress_pool`,
  `enabled`.
- **warmup_schedules** — `vmta_id`/`ip`, `curve` (jsonb/ref), `status` (active | paused | completed),
  `started_at`, `stage`. (`0036_ip_warmup`.) Delivery stats derived from `mail_records`.
- **delivery_blueprints** — `name`, `content` (jsonb), `status` (per `0037`); seedable built-ins.
- **automation_rules** (shaping/TSA) — `name`, `rule` (jsonb), `status` (per `0038_tsa_automation_rules`).

## Deliverability & domain safety (config + cache)

- **dkim_domains** — `domain`, `selector`, `private_key` (encrypted), `public_key`, `enabled`.
- **suppression_entries** *(durable mirror)* — `address`/`domain`, `mailclass` (per `0047`), `reason`,
  `source`, `expires_at` (TTL, per `0022`). **Redis cache** holds the live set with per-entry TTL for
  SMTP-time checks; DB is the mirror. Transition: expired entries (TTL) stop blocking.
- **tls_policies** — `domain`, `mode` (require | relax | disable, per `0059`). (`require_tls_domains`
  `0018`.)
- **bounce_rules** — `pattern`/`classification`, `action`, `min_attempts` (per `0045`),
  `suppress_ttl` (per `0046`), `builtin`, `enabled` (per `0016`/`0044`). Reset-to-defaults supported.
- **bounce_action_rules** — mapping classification → action (per `0044`).
- **dsn_messages** *(hypertable or table, per `0049`)* — captured async DSNs: `verp`, `recipient`,
  `classification`, `raw`, `diagnostic`.
- **feedback_loops** / **fbl_domains** / **fbl_endpoints** — FBL config (per `0008`/`0020`/`0021`),
  `require_verification` gate (global setting), provenance fields (per `0029_feedback_verification`).

## Inbound (config)

- **inbound_routes** — `domain`/match, `type` (maildir | forward | webhook), `destination`
  (maildir path | smarthost | webhook url), `spam_scan` (per `0031`, off|tag|enforce), `enabled`
  (`0030_inbound_routes`).

## Events / observation (hypertables)

- **mail_records** *(hypertable, `0002_event_hypertables`)* — KumoMTA log records: `kumo_id` (dedupe key),
  `type` (reception/delivery/bounce/…), `recipient`, `sender`, `from_header` (per `0019`), `domain`,
  `mailclass`, `classification` (per `0039`), `egress_source` (per `0025`), `diagnostic` (per `0023`),
  `response`, `next_attempt`, `occurred_at`. Continuous aggregates (`0003`) power the dashboard.
- **bounce_records** — classified bounces linked to recipients (feeds auto-suppression).
- **dmarc_reports** / **dmarc_records** / **dmarc_domains** *(per `0024_dmarc`)* — parsed aggregate reports
  + per-row records + domain rollups; stats queries.
- **rspamd_filter_results** *(hypertable, per `0032`)* — `message_id`, `score`, `action`, `symbols`
  (jsonb).
- **worker_error_logs** *(per `0026`)* — `worker`, `error`, `context` (jsonb), `occurred_at`.

## Inbox / ESP monitoring (config + events)

- **monitoring_accounts** — `provider`, `protocol` (imap|pop3), `host`, `port`, `username`,
  `password` (encrypted), `enabled` (per `0055_mail_provider_monitoring`).
- **monitoring_probes** *(per `0057`/`0058`)* — `account_id`, `subject`/token, `sent_at`, `status`,
  `placement` (inbox|spam|missing), `raw_message` (per `0058`), `fetch_backoff` (per `0061`).
- **monitoring_probe_events** *(per `0060`)* — per-probe lifecycle events.
- Global monitoring knobs per `0056_global_settings_monitoring`. LLM header analysis attaches to a probe.

## Configuration knobs & system (config)

- **global_settings** *(singleton, `0004`/`0041`/`0043`/`0056`)* — rspamd_mode/url, egress_ehlo_domain,
  log_stream_redis_url, esmtp_listen/http_listen, egress retry schedule, bounce_domain,
  auto_suppress_hard_bounces/soft_bounce_threshold, suppression_ttl, dmarc_report_email,
  fbl_require_verification, inbound_maildir_base_path, admin_http_addr/tls, acme_renew_*, prometheus_url,
  pin_egress (per `0043`), classify toggles (per `0041`), monitoring knobs. Values override process-config
  defaults at render time.
- **subject_classifications** *(per `0040`/`0051`)* — `match` rule + `match_conditions`, `mailclass`/label,
  optional LLM-assisted.
- **event_processors** *(per `0048`)* — `name`, `driver` (redis | webhook | greenarrow), `config` (jsonb),
  `enabled`; testable.
- **retention_policies** *(per `0034`)* — per-table `compress_after`, `drop_after`; manual run supported.
- **system_monitor / monitor_settings** *(per `0050`)* — thresholds + notification channel (SMTP
  notifier); test-notification supported.
- **config_state** *(per `0010`/`0011`/`0042`)* — applied policy `content`, `checksum`, `init_checksum`,
  `applied_at`, `applied_by` (drives drift detection + pending-vs-running diff).

## ACME / TLS (config)

- **acme_accounts** *(per `0012_acme`)* — account key (encrypted), contact, directory URL.
- **acme_certificates** — `domains[]`, `pem`/`key` (encrypted), `issued_at`, `expires_at`, `status`.
- **acme_dns_providers** *(per `0014`)* — `provider`, `credentials` (encrypted), `config` (jsonb).

## Security / injection (config)

- **injection_credentials** *(per `0052`/`0053`)* — `name`, `username`, `password` (encrypted), `enabled`,
  listener settings. Authenticates the GreenArrow-compatible injection listener.

## Derived: the ConfigSnapshot (rendered, not stored)

`ConfigSnapshot` (in `iris-core`) is assembled by reading the active config tables + resolved
`global_settings`, with every collection sorted by a stable key. `iris-policy` renders it to Lua
deterministically; `Checksum` = SHA-256(full output), `InitChecksum` = SHA-256(init block). Persisted only
as `config_state` after a successful apply.

## Cross-cutting rules

- All secret columns are AES-GCM ciphertext; API DTOs omit them (write-only set-password endpoints).
- Event hypertables use `occurred_at` as the time dimension; retention + continuous aggregates attach to
  them.
- Repository traits are defined in `iris-core`; sqlx impls in `iris-db`; the suppression cache spans
  `iris-redis` (cache) + `iris-db` (mirror) behind one repository trait.
