# Data model: Move waiting mail

Migration `0048_queue_moves.sql`.

## node_commands (changed)

`kind` also allows `move_queue`. For it, `argument` is JSON: `{ "id", "queue", "target", "reason" }`.

## queue_moves (new)

| Field | Meaning |
|---|---|
| id | uuid |
| source | the queue, or `provider:<key>` |
| target | group or VMTA, at most 255 characters |
| reason | at most 200 characters |
| created_by, created_at | who and when |
| state | `running`, `done`, `incomplete`, `failed` |
| parts | JSON list, one per queue and node: order id, command id, queue, node, found, arrived, state, result |
| queues | the queues it takes mail from; a second move of one of them is refused while this one runs |
| finished_at | when the counting ended |

Rows older than 30 days are removed with the other queue history.
