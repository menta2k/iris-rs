# Implementation Plan: Automatic switch of the database

## Decisions

| Question | Decision | Why |
|---|---|---|
| Who decides | The Raft leader; `SetDatabase { number, server }` in the log | One order of decisions for all nodes, also if two nodes think that they lead |
| Where `auto` is stored | In the same log | It has to be readable without the database |
| No lost write | `synchronous_standby_names = 'ANY 1 (…)'` with explicit names | A copy that is being made must not count as a standby |
| No second primary | Clear `primary_conninfo` on both standbys before comparing | The old primary may still reach a standby when the leader does not reach it |
| Which standby | Row `iris_primary(timeline)`, then replay position | Positions of different timelines cannot be compared |
| Rights | `ALTER SYSTEM` on `primary_conninfo`, `pg_reload_conf`, `pg_promote`, `pg_monitor`, and the four functions of `pg_rewind` for `iris_replication` | No superuser over the network |
| Repair | `pg_rewind`, otherwise `pg_basebackup` | Seconds instead of a full copy |
| Changes kept for a standby | One slot per standby, 10 GB at most | As in spec 032 |

## Structure

- `crates/iris-cluster/src/raft/type_config.rs`, `store.rs` – the entries
- `crates/iris-cluster/src/switch.rs` – the rules, without a database
- `crates/iris-db/src/switch.rs` – the steps on the servers
- `crates/iris-workers/src/database_switch.rs` – the watcher on the leader
- `bin/iris/src/database/` – three servers, `auto`, `repair`, the socket
- API, dashboard, Self Test, alert, docs

## Constitution

Tests first for the rules. Real servers for the steps. The crash test of the prototype becomes the acceptance test. Without the automatic switch nothing changes.
