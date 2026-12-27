# Data Model: Live integrations

Migration `0024_live_integrations.sql`. Additive.

## AcmeCertificate (`acme_certificates`, existing)

| Field | Type | Rule |
|---|---|---|
| `status` | text | `pending`, `active`, `failed`, `expired` or `simulated` |
| `cert_pem` | text | full chain; required when `active` |
| `key_pem` | text | AES-GCM encrypted; required when `active`; never returned |
| `last_error` | text | new; at most 500 characters |
| `attempts` | integer | new; >= 0 |
| `next_attempt_at` | timestamptz | new; nullable |
| `fingerprint` | text | new; SHA-256 of the certificate |
| `dns_provider_id` | uuid | new; references `dns_providers` |

Migration: rows that are `active` without `key_pem` become `simulated`.

Transitions: `pending` → `active` or `failed`; `failed` → `pending` on retry; `active` stays `active` while renewing and becomes `expired` only at its expiry.

## AcmeAccount (`acme_accounts`, existing)

| Field | Type | Rule |
|---|---|---|
| `directory_url` | text | https |
| `credentials_enc` | text | new; AES-GCM encrypted; never returned |

## DnsProvider (`dns_providers`, existing)

| Field | Type | Rule |
|---|---|---|
| `name` | text | 1 to 64 characters |
| `driver` | text | `cloudflare` |
| `config_enc` | text | AES-GCM encrypted JSON holding `api_token`; never returned |

## NotificationChannel (`notification_channels`, new)

| Field | Type | Rule |
|---|---|---|
| `id` | uuid | primary key |
| `name` | text | unique, 1 to 64 characters |
| `kind` | text | `email` or `webhook` |
| `target` | text | email address or URL |
| `config` | jsonb | non-secret settings, such as SMTP host and port |
| `secret_enc` | text | AES-GCM encrypted; never returned |
| `enabled` | boolean | default true |

## MonitoringProbe (`monitoring_probes`, existing)

| Field | Type | Rule |
|---|---|---|
| `status` | text | `queued`, `sent`, `fetched`, `expired` or `failed` |
| `placement` | text | `inbox`, `spam`, `missing` or `unknown`; nullable |

Transitions: `queued` → `sent` or `failed`; `sent` → `fetched` or, after 24 hours, `expired` with placement `missing`.

Migration: existing `sent` probes were never mailed, so they become `failed`.

## RetentionState (`retention_state`, new)

| Field | Type | Rule |
|---|---|---|
| `id` | integer | primary key, always 1 |
| `confirmed_at` | timestamptz | nullable; NULL blocks deletion |
| `last_run_at` | timestamptz | nullable |
| `last_result` | jsonb | chunks removed and compressed per table |

## RetentionPolicy (`retention_policies`, existing)

| Field | Rule on save |
|---|---|
| `table_name` | one of the four hypertables in research D8 |
| `compress_after_days` | >= 1 and less than `drop_after_days` |
| `drop_after_days` | >= 1 |
