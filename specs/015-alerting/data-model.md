# Data Model: Alerting

## alert_rules

| Field | Type | Rule |
|---|---|---|
| id | uuid | primary key |
| name | text | required, unique, at most 100 characters |
| kind | text | one of the kinds of FR-001 |
| params | jsonb | valid for the kind: `limit` (rates in percent), `by` (`provider` or `source`), `provider`, `source`, `min_messages`, `days` |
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

See the migration for the columns. The start and the end of an incident have one row for each channel; an end is only sent after its start.

## ip_health

The latest answers of the blocklists for each address of a VMTA. 016 extends it.

## Decisions made while building

- Bounces and deferrals: this hour and the one before; complaints: 24 hours.
- *Node not seen* covers a silent Iris (cluster only) and a KumoMTA that does not answer. Workers of a silent node are "not known", so one problem gives one incident.
- *Configuration not taken* is "not known" while a deployment is unfinished.
- At most 20 unresolved incidents for a rule.
- The end goes to every channel that heard of the start, even during a silence.
- A silence or maintenance delays the notification of the start until it ends.
- A channel that is added to a rule hears of its open incidents.
- The end is not sent to a channel for which the start and all reminders were given up.
- A problem that did not last long enough yet is dropped if nothing is known about it for longer than the recovery takes.
- A rate with too few messages now, but enough in the last 24 hours (complaints: 48), is "not known".
- Texts name counts, nodes and worker names, never error messages or recipient addresses.
- *Suppressions rising* counts neither manual entries nor imports.
