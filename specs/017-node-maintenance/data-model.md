# Data Model: Node maintenance

## cluster_nodes (changed)

`maintenance_since timestamptz` (optional; set means in maintenance), `maintenance_by text`, `maintenance_reason text` (at most 200 characters).

## deployments

| Field | Type | Rule |
|---|---|---|
| id | bigint | primary key |
| version, revision | bigint, text | required; the configuration version |
| state | text | `running`, `stopped`, `done`, `cancelled`; at most one row `running` or `stopped` |
| soak_secs | integer | required, 5 to 3600, default 30 |
| reason | text | why it stopped; at most 500 characters |
| created_by, created_at, finished_at | | |

## deployment_nodes

| Field | Type | Rule |
|---|---|---|
| deployment_id, node_id | | primary key |
| position | integer | required; order |
| state | text | `waiting` → `installing` → `checking` → `done`; or `failed`, `skipped` |
| started_at, installed_at, finished_at | timestamptz | optional |
| error | text | at most 500 characters |
