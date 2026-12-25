# Quickstart results — cluster provider (compose)

Ran the cluster behavioral suite against the long-running `iris-e2e-cluster` docker-compose
stack (3× iris in an openraft cluster, shared Postgres + 6-node Valkey cluster, SOCKS
proxy + haproxy; **stub kumod** — no real SMTP delivery on this stack).

Command:

```
E2E_PROVIDER=compose cargo test -p e2e-behavior --test cluster
```

## Result

```
test [cluster,live,US6] cluster-config-propagation      ok
test [cluster,live,US6] cluster-secret-materialization  ok
test [cluster,live,US7] cluster-aggregate-throttle      ignored
test [cluster,live,US7] cluster-source-pinning          ignored
test [cluster,live,US8] cluster-degraded-gating         ok

test result: ok. 3 passed; 0 failed; 2 ignored; 0 measured; 0 filtered out; finished in ~13s
```

**3 passed, 2 correctly skip-gated.**

## What each passing scenario proved

- **cluster-config-propagation (T035, FR-018)** — `apply` on node 0 advances the published
  epoch; polling all three nodes' `/cluster/status` shows every node adopts it
  (`min adopted_epoch == published_epoch`) while quorum holds.
- **cluster-secret-materialization (T036, FR-020/FR-029)** — the DKIM signing key the published
  config references (`/kumo-config/applied` → `data.content`) is materialized to a `0600`,
  non-empty file on *every* node; the published content carries the key *path* only — no
  `PRIVATE KEY` material appears in it.
- **cluster-degraded-gating (T039, FR-023)** — with Postgres forced down, `apply` is refused
  (503) and the published epoch does not move; after Postgres is restored, config writes resume
  (`apply` succeeds again) and all nodes reconcile to the published epoch.

## Why the two skips are correct

`cluster-aggregate-throttle` (T037) and `cluster-source-pinning` (T038) assert **on-the-wire**
kumod behavior (aggregate delivered rate; stable source IP across retries). They require the
`MetricsRead` and `TlsInspect` capabilities respectively, which this **stub-kumod** cluster
stack does not advertise — so the capability gate (FR-027) skips exactly those two scenarios
rather than failing them or the suite. They become runnable on a cluster stack that runs real
kumod per node.

## Stack fix required for convergence

The cluster iris containers originally ran as uid 999 (`iris`), which could not create the DKIM
key directory the secret materializer writes to; every reconcile pass aborted and nodes never
adopted past epoch 1. Running iris as root in the cluster stack (`user: root` on the `x-iris`
anchor) lets the materializer create the key dir, after which the cluster converges cleanly
(all nodes `in_sync`, quorum held).
