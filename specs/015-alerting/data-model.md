# Data Model: Alerting

## alert_rules

| Field | Type | Rule |
|---|---|---|
| id | uuid | primary key |
| name | text | required, unique, at most 100 characters |
| kind | text | one of the kinds of FR-001 |
| params | jsonb | valid for the kind: `limit`, `provider`, `source`, `min_messages`, `days` |
| severity | text | `info`, `warning`, `critical` |
| for_secs | integer | 0 to 86,400 |
| repeat_secs | integer | optional; 900 to 604,800 |
| channels | uuid[] | required, may be empty |
| enabled | boolean | required |

## alert_incidents

| Field | Type | Rule |
|---|---|---|
| id | bigint | primary key |
| rule_id | uuid | optional after the rule was deleted; `rule_name` stays |
| subject | text | required; unique with `rule_id` while not resolved |
| state | text | `pending`, `open`, `resolved` |
| severity, summary, value | | |
| started_at, opened_at, good_since, resolved_at | timestamptz | |
| acknowledged_by, acknowledged_at | | optional |
| silenced | boolean | required |

## alert_events

`incident_id`, `at`, `kind` (`opened`, `notified`, `failed`, `acknowledged`, `note`, `silenced`, `resolved`), `actor`, `text` (at most 1,000 characters).

## alert_silences

`id`, `rule_id` optional, `subject` optional (at least one), `until` required, at most 30 days ahead, `reason` required, `created_by`, `created_at`.

## alert_outbox

`id`, `incident_id`, `channel_id`, `event`, `attempts`, `next_at`, `leased_until`, `sent_at`, `error`; unique (`incident_id`, `channel_id`, `event`).
