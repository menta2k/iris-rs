# Implementation Plan: KumoMTA, rspamd and kumo-proxy on every node

**Spec**: [spec.md](./spec.md)

| Part | Where |
|---|---|
| Which policy KumoMTA loads, since when it runs, ways to restart it | `crates/iris-mta/src/inspect.rs`, `live.rs` |
| Every node reports every 10 seconds | `crates/iris-workers/src/node_services.rs`, table `node_services` (migration 0036) |
| Judgement and advice; `GET /cluster/services`; Self Test group `services` | `crates/iris-api/src/handlers/node_services.rs` |
| Dashboard | `frontend/src/components/NodeServices.vue` |
| `iris kumomta install`, `status`, `uninstall` | `bin/iris/src/kumomta/`: `plan.rs` decides without changing anything, `files.rs` writes |
| Restart when passwords changed | `needs_restart` in `iris-mta`, used by Apply and by the cluster reconcile |
| Rights of key and password files | `crates/iris-secrets/src/materialize.rs` |

The generated policy does not change. The kumo-proxy column uses the route reports of spec 021.
