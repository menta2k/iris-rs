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

`iris:warmup:<vmta name>` = limit per node, e.g. `500/day,max_burst=21`. Missing means no limit only if the policy's own fallback is empty.
