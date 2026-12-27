# Data Model: Queue management

## node_queues

| Field | Type | Rule |
|---|---|---|
| node_id, queue | text | required; primary key |
| messages | bigint | required, >= 0 |
| oldest_at, next_attempt_at | timestamptz | optional |
| seen_at | timestamptz | required |

Removed when kumod no longer reports it. `node_queue_state(node_id, seen_at, error)` tells when a node reported last.

## node_queue_history

`node_id`, `queue`, `at`, `messages`; primary key (`node_id`, `queue`, `at`); kept 24 hours.

## queue_suspensions

| Field | Type | Rule |
|---|---|---|
| id | uuid | primary key |
| queue | text | required, not broad; unique with `node_id` |
| node_id | text | required; empty means all nodes |
| except_nodes | text[] | nodes it was resumed on; only with empty node_id |
| until | timestamptz | optional; empty means until resumed |
| reason | text | at most 200 characters |
| created_by, created_at | | required |

## node_commands

| Field | Type | Rule |
|---|---|---|
| id | uuid | primary key |
| node_id | text | required |
| kind | text | `bounce_queue` or `retry_queue` |
| argument | text | required |
| state | text | `pending` → `running` → `done` or `failed`; `pending` → `expired` after 60 s |
| result | text | at most 500 characters |
| created_by, created_at, finished_at | | |
