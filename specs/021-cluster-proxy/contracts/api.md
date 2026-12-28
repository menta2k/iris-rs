# API

`GET /api/v1/cluster/proxy-routes` (`cluster:read`): `{ "data": [route] }`, for all nodes and enabled VMTAs of the applied configuration (before the first Apply: of the pending one).

| Field | |
|---|---|
| `node_id` | the node that sends |
| `ip` | the sending address |
| `owner_node` | the node it belongs to, or null; also null if the VMTA names the proxy itself |
| `endpoint` | the proxy, or null if it is used directly or there is none |
| `state` | `works`, `no_proxy`, `unreachable`, `not_a_proxy`, `login_required`, `address_missing`, `unknown` |
| `level` | `ok`, `warning`, `failed`, `unknown` |
| `detail` | text |
| `advice` | what to do; empty if it works |
| `checked_at` | null if there is no report |

`POST /api/v1/tools/self-test`: another group, `routing`.

`GET /api/v1/kumo-config/preview`: `route_problems`, a list of texts about routes with level `failed`.

# Command

```
iris proxy install [--listen IP:PORT] [--allow-public] [--no-register] [--dry-run]
iris proxy status
iris proxy uninstall [--dry-run]
```

`--config FILE` (default `/etc/iris/iris.yaml`) and `--env-file FILE` (default `/etc/iris/iris.env`) as for the service. Exit code: 0 good, 1 a problem, 2 wrong usage.
