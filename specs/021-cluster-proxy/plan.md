# Implementation Plan: Routes between nodes through kumo-proxy

**Branch**: `021-cluster-proxy` | **Spec**: [spec.md](./spec.md)

## Decisions

- **D1 Probe**: kumo-proxy's SOCKS5 `BIND` binds the given address on its own host and answers at once, without connecting to anyone. KumoMTA does the same before each connection. A probe is: connect, greeting, `BIND address:0`. It then sends a request that kumo-proxy declines, because the proxy logs an error for a client that just leaves.
- **D2 Who checks**: every node for itself, since only it knows what it can reach. A job per node writes `proxy_route_checks`; everything else reads this table. Same pattern as the queues (spec 014).
- **D3 What is checked**: `iris_policy::proxy_routes::routes` builds on `node_identity`, which the renderer uses. A test compares it with the rendered policy.
- **D4 What is expected**: readers compute the routes of every node from the registry and the VMTAs and look up the reports, so a node that says nothing shows up as unknown.
- **D5 Own addresses**: in a cluster the node also tries to bind the addresses that it uses directly. This only warns, because Iris may run in another container than KumoMTA.
- **D6 Service**: unit `iris-kumo-proxy.service`, run as `kumod`, `--listen` (works with all versions). The first line marks it as ours. An existing `kumoproxy.service` from KumoMTA's guide is left alone.
- **D7 Access**: kumo-proxy limits clients only by login, which needs credentials in the policy; the policy never has secrets. So: private address and firewall.
- **D8 Endpoint**: written to the registry directly, as each node does with its identity at the start, plus an audit entry. The other nodes take it within seconds, without Apply.

## Structure

- `crates/iris-core/src/proxy_route.rs`: types and repository trait
- `crates/iris-policy/src/proxy_routes.rs`: routes of a node, state of all routes
- `crates/iris-selftest/src/proxy.rs`: the probe; category `routing`
- `crates/iris-db/migrations/0035_proxy_routes.sql`, `src/repo/proxy_routes.rs`, `alert_conditions.rs`
- `crates/iris-workers/src/proxy_routes.rs`: the job
- `crates/iris-api/src/handlers/proxy_routes.rs`: `GET /cluster/proxy-routes`; used by Self Test and preview
- `bin/iris/src/proxy/`: the command
- `frontend`: Self Test, Cluster Health, KumoMTA Config

## Constitution

Tests first; no secrets involved; permissions `tools:read`, `cluster:read`, `vmta:read` as on the pages; policy unchanged.
