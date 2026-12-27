# Data Model: Domain health and suppressions

## bounce_rules (changed)

`position integer` required, unique, >= 1; `pattern` 3 to 200 characters; `action` `suppress`, `soft` or `ignore`; `min_attempts` 1 to 100; `suppress_ttl` optional, 60 to 315,360,000 seconds, empty uses the global setting. Rows with `builtin` are deleted.

`bounce_rule_counters(rule_id, address, count, last_at)`: primary key (`rule_id`, `address`); cleared by a delivery.

## domain_health

| Field | Type | Rule |
|---|---|---|
| domain | text | primary key |
| status | text | `ok`, `warning`, `failing`, `unknown` |
| results | jsonb | required; list of `{ check, status, detail, expected }` |
| checked_at, changed_at | timestamptz | required |

`domain_health_changes(domain, at, from_status, to_status, detail)`: kept 400 days.

## dkim_rotations

| Field | Type | Rule |
|---|---|---|
| domain_id | uuid | primary key; one per domain |
| selector | text | required; a DNS label, not the current one |
| private_key | text | encrypted; removed when retired |
| public_key | text | required |
| state | text | `pending` → `switched` → `retired` |
| old_selector | text | after the switch |
| created_at, switched_at | timestamptz | |

## suppression_entries (changed)

Index for searching parts of `lower(address)` (`pg_trgm` if available, else without).
