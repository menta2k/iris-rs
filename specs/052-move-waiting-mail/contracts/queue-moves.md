# Contract: moving waiting mail

All need `queue:control`; the list needs `queue:read`.

## GET /api/v1/queues/move/options?queue=<name> | provider=<key>

`200`: `{ source, provider, group, messages, blocked, queues: [{ queue, group, messages, movable, why_not }], targets: [{ name, kind: group|vmta, usable, why_not }] }`

## POST /api/v1/queues/move

Body: `{ queue | provider, target, reason? }`.

- `200`: `{ id, state, summary, found, arrived, unaccounted, queues: [{ queue, found, arrived, unaccounted, nodes: [{ node, state, result, found }] }] }`
- `400 VALIDATION`: unknown or unusable target (with the reason), target equals the group in use, queue not movable, both or neither of `queue` and `provider`
- `409 CONFLICT`: no mail is waiting there; a move of that queue is running; the saved configuration is not applied on every node

## GET /api/v1/queues/moves

`200`: the moves of the last 24 hours, newest first, and older ones that are `incomplete`.
