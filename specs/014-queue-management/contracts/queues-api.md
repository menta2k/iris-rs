# API: queues

- `GET /queues?node=&search=&page=&page_size=` (`queue:read`) → `{ data: [{ name, messages, status, growth_1h, oldest_at, next_attempt_at, suspension: { until, by, reason } | null, nodes: [{ node_id, messages, status }] }], meta: { total, page, page_size, messages, nodes: [{ node_id, seen_at, stale, error }] } }`. `name`, `messages` and `status` are as before. `nodes` of a queue lists all nodes that have it, also with `node`.
- `GET /queues/{name}/errors` (`mail:read`) → `{ data: [{ response, count, last_at }], recorded }`.
- `POST /queues/action` (`queue:control`) `{ action: suspend|resume|bounce|retry, queue, node?, duration_secs?, reason? }` → `{ data: { summary, nodes: [{ node_id, state, result }] } }`. Without `node` it is for all nodes. 400 for a queue that would match everything. `duration_secs` only with `suspend`: 60 to 31,536,000.
- `DELETE /queues/nodes/{node_id}` (`queue:control`) → 204. Removes a node that does not report any more; 409 if it does, 404 if it is unknown.
