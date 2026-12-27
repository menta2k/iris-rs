# Data Model: Node maintenance

## cluster_nodes (changed)

`maintenance_since timestamptz` (optional; set means in maintenance), `maintenance_by text`, `maintenance_reason text` (at most 200 characters), `maintenance_refuses_since timestamptz` (set by the node once its policy refuses mail; without it a node never counts as empty).

`adopted_snapshot jsonb`, `adopted_format integer`: what the node uses, so that a node that waits for its turn can still render again (maintenance, a peer's proxy, a restart).

## config_state (changed)

`deployment_id bigint`: the deployment the published configuration came with; null means all nodes take it at once.

## node_queue_state (changed)

`messages bigint`: all messages in KumoMTA, also those being sent right now.

## deployments

| Field | Type | Rule |
|---|---|---|
| id | bigint | primary key |
| version, revision | bigint, text | required; the configuration version |
| previous_version | bigint | optional; what was active before |
| state | text | `running`, `stopped`, `done`, `cancelled`; at most one row `running` or `stopped` |
| soak_secs | integer | required, 15 to 3600, default 30; KumoMTA needs up to 10 seconds to notice a changed policy |
| reason | text | why it stopped; at most 500 characters |
| created_by, created_at, finished_at | | |

## deployment_nodes

| Field | Type | Rule |
|---|---|---|
| deployment_id, node_id | | primary key |
| position | integer | required; order |
| state | text | `waiting` → `installing` → `checking` → `done`; or `failed`, `skipped` (was off, takes it later), `excluded` (failed and was left out, keeps what it has) |
| started_at, installed_at, finished_at | timestamptz | optional |
| healthy_since, checked_at | timestamptz | optional; KumoMTA's first and last answer after the installation |
| error | text | at most 500 characters |
