# Data Model: Provider analytics

## mail_stats_hourly

| Field | Type | Rule |
|---|---|---|
| hour | timestamptz | required; full hour |
| provider | text | required; key from the provider list, or `other` |
| egress_source | text | required; empty if unknown |
| domain | text | required; recipient domain, one of the 100 largest of the hour, else empty |
| kind | text | required; `delivered`, `bounced`, `expired`, `deferred`, `received`, `complained` |
| count | bigint | required, >= 1 |

Primary key: all but `count`.

## Changes

- `mail_records`, `mail_events`: `provider text` optional, `ingested_at timestamptz` default `now()`, indexed.
- `feedback_reports`: `provider`, `egress_source` text, optional; from the message it names.
- `statistics_state` (one row): `processed_until timestamptz`, `backfilled_from timestamptz`.

## Rates (response)

Each is a number from 0 to 1, or null if unknown. `few` is true below 100 messages.
