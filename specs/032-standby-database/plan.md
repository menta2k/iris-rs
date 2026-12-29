# Implementation Plan: A standby copy of the database

## Decisions

| Question | Decision | Why |
|---|---|---|
| How to find an outdated primary | The timeline, which PostgreSQL raises at each promotion, with the system identifier | An ordinary user can read both; tested with real servers |
| How to be sure after a restart | Majority of nodes, over the authenticated channel of the cluster | Any two majorities share a node, so a promotion that was used is always known |
| How to move the connections | `Pool::set_connect_options`, a check in `after_connect`, and the age of a connection in `before_acquire` | All repositories keep their pool |
| Login for the replication | HMAC of `cluster.secret` | Both nodes have it; nothing new to store |
| Remote promotion for `switchover` | `EXECUTE` on `pg_promote` for the replication role | No superuser over the network |
| Settings of both servers | One file `conf.d/iris.conf`, the same on both apart from the address of the other | A swap needs no change of the configuration |

## Structure

- `crates/iris-config/src/database.rs` – `data.database.hosts`
- `crates/iris-core/src/database_state.rs` – what is shown
- `crates/iris-cluster/src/database.rs` – the stored timelines; `raft/database.rs` – the messages
- `crates/iris-db/src/follow.rs` – finding the primary, the checks of the pool
- `bin/iris/src/database/` – the commands
- `crates/iris-api/src/handlers/database.rs` – `GET /api/v1/cluster/database`, Self Test
- `frontend/src/components/DatabaseServers.vue`
- `docs/standby-database.md`

## Constitution

Tests first for the rules; real PostgreSQL servers for following, and Debian packages for the commands. Files below 800 lines. The default without `hosts` is unchanged.
