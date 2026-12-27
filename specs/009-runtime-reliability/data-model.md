# Data Model: Runtime reliability

Migration `0023_runtime_reliability.sql`. Additive only, so old nodes keep working during a rolling upgrade.

## Suppression (`suppression_entries`, existing)

No new columns. Write rules for automatic sources (`log`, `dsn`, `soft-bounce`, `fbl`):

- `Suppression.source`: active `manual` rows are never changed by an automatic source. An expired row blocks nobody, so it is replaced whoever made it.
- `Suppression.expires_at`: the later expiry wins; NULL (never) beats any date.
- `Suppression.address`: stored trimmed, in the spelling it was given. The SMTP-time lookup uses the exact address kumod passes, so the sync worker writes both the stored and lowercase forms.

## SuppressionCacheSync (`suppression_cache_sync`, new)

| Field | Type | Rule |
|---|---|---|
| `address` | text | primary key |
| `version` | bigint | from a sequence, replaced on every mark |
| `marked_at` | timestamptz | default now() |

Lifecycle: marked with the change → applied to Redis → deleted if `version` is unchanged.

## SuppressionImport (`suppression_import`, new)

| Field | Type | Rule |
|---|---|---|
| `id` | integer | primary key, always 1 |
| `completed_at` | timestamptz | NULL until every Redis primary was scanned |
| `repeated_at` | timestamptz | set by the second scan, at least 24 hours after `completed_at`; never repeated again |

## SoftBounceCounter (`soft_bounce_counters`, new)

| Field | Type | Rule |
|---|---|---|
| `address` | text | primary key, lowercase |
| `count` | integer | >= 1 |
| `last_at` | timestamptz | the count restarts at 1 when older than 30 days |

Deleted on delivery, and when the threshold is reached.

## DsnMessage (`dsn_messages`, existing)

| Field | Type | Rule |
|---|---|---|
| `stream_id` | text | new, nullable, indexed; at most one row per non-null value |

## WorkerStatus (`worker_status`, new)

| Field | Type | Rule |
|---|---|---|
| `node_id` | text | primary key part; `local` when not clustered |
| `worker` | text | primary key part |
| `state` | text | `starting`, `running`, `waiting` or `stopped` |
| `heartbeat_at` | timestamptz | required |
| `last_success_at` | timestamptz | nullable |
| `restarts` | bigint | >= 0, since process start |
| `last_error` | text | nullable, at most 500 characters, no message content or credentials |
| `started_at` | timestamptz | required |

`stalled` is derived: `heartbeat_at` older than 60 seconds and state is not `stopped`.

Transitions: `starting` → `running` → `waiting` (failed, backing off) → `running`; any → `stopped` on graceful shutdown.

## GlobalSettings (`global_settings`, existing)

| Field | Rule on save |
|---|---|
| `suppression_ttl_secs` | 0 to 315360000 (10 years); 0 means never expires |
| `soft_bounce_threshold` | 0 to 1000; 0 disables |
| `bounce_domain` | empty or a valid domain |
