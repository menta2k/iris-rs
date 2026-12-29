# Plan: Valkey balances itself, and both clusters on Cluster Health

- `iris-core::valkey_state`: the members, and the pure rules `to_move` and `crowded`.
- `iris-redis::topology`: reads `CLUSTER NODES` and `CLUSTER INFO` from the first seed that answers; checks the copy with `INFO replication`; sends `CLUSTER FAILOVER`. Own short connections, so a blocked read does not hold them up.
- `iris-workers::valkey`: a job on every node. It publishes the state through a `watch` channel, like the database, and acts only on the leader.
- `iris-api::handlers::valkey`: words, levels and advice for the page and Self Test.
- Frontend: `ValkeyCluster.vue`; `DatabaseServers.vue` also on Cluster Health; shared badges in `services/levels.ts`. Both load again every 10 seconds.
- No migration, no setting.
