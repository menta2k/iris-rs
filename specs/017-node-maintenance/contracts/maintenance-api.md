# API: maintenance and deployments

- `PUT /cluster/nodes/{node_id}/maintenance` (`cluster:write`) `{ enabled, reason?, confirm_last? }` → `{ data: { node_id, maintenance } }`, `maintenance` as below. 409 `LAST_NODE` without `confirm_last`.
- `GET /cluster/nodes` and `/cluster/status` additionally return `maintenance: { since, by, reason, state: accepting|draining|empty|unknown, messages }` or null.
- `GET /health/traffic` (no login, outside `/api/v1`) → 200 `{"status":"ok"}`, or 503 with `maintenance` or `mta_unavailable`.
- `POST /kumo-config/apply` accepts `rollout: { mode: "all" | "one_by_one", soak_secs?, order? }`. 409 `DEPLOYMENT_ACTIVE` during an unfinished one. `one_by_one` also needs `cluster:write`.
- `GET /kumo-config/status` additionally returns `behind`: the nodes that do not use the active configuration. Preview compares those with what they really use.
- `GET /cluster/deployments/current` (`cluster:read`) → `{ data: { id, version, state, reason, nodes: [...] } | null }`; `GET /cluster/deployments` lists earlier ones.
- `POST /cluster/deployments/{id}/{retry|skip|cancel}` (`cluster:write`): try the failed node again; continue without it; stop and leave the rest as they are.
