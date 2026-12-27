# Data Model: IP reputation and warm-up

## warmup_schedules (changed)

| Field | Type | Rule |
|---|---|---|
| vmta_id | uuid | required for new ones; one schedule that is not completed per VMTA |
| plan | integer[] | 1 to 90 daily numbers, each 1 to 100,000,000, not falling |
| stage | integer | 0 to length of `plan` - 1 |
| stage_since | timestamptz | start of the current day |
| status | text | `draft`, `active`, `paused`, `completed` |
| pause_reason | text | at most 300 characters |
| auto_resume | boolean | default false |
| max_bounce_rate, max_deferral_rate, max_complaint_rate | real | > 0 and <= 1; defaults 0.05, 0.2, 0.001 |

`warmup_events(schedule_id, at, kind, stage, daily_limit, actor, detail)`.

## ip_health

| Field | Type | Rule |
|---|---|---|
| ip | text | primary key |
| listed_on | jsonb | required; `[{ zone, since, detail }]` |
| unknown_lists | text[] | required |
| reverse_dns | jsonb | `{ status, name, detail }` |
| checked_at | timestamptz | required |

## Redis

`iris:warmup:<vmta id>:<address>` = limit per node, e.g. `460/day,max_burst=20`, or `none`. Written every minute, kept 30 days. If it is missing, the number of the first day in the policy counts.

## Decisions

- The limit is N − N/24 per day plus N/24 at once, so 24 hours never have more than N.
- It is divided by all registered nodes, also those in maintenance, because they still send what they have; not with `cluster_throttles`.
- The policy has only the first day's number, so a new day is no change to apply.
- `stage_since` stays empty until the published configuration contains the warm-up.
- Only pauses by Iris end by themselves. After a resume by a person, older signals do not count.
- Differences of warm-ups between versions cannot be restored; a restore leaves warm-ups as they are.
- No new policy format: older nodes ignore the limit, so the release notes ask to update all nodes first.
