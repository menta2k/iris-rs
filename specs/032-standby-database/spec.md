# Feature Specification: A standby copy of the database

**Feature Branch**: `032-standby-database`
**Created**: 2026-12-29
**Status**: Accepted

## Why

PostgreSQL runs on one node. If that node is lost, nobody can sign in and nothing can be changed. A database cluster (Patroni, etcd, HAProxy) solves it, but adds three services on every node. This feature uses only PostgreSQL's own replication and Iris itself.

## User stories

### US1 – Iris follows the database (P1)

The administrator gives Iris the addresses of both database servers. Iris uses the one that is the current primary, and moves to the other one after a switch, without a restart.

1. **Given** two servers, **when** the standby is promoted, **then** every Iris node writes to it within 15 seconds.
2. **Given** a promoted standby, **when** the old primary returns and still acts as primary, **then** no Iris node writes to it.
3. **Given** a promoted standby that is down, **when** only the old primary answers, **then** Iris refuses it.
4. **Given** a node that was off during the promotion, **when** it starts and reaches no other node, **then** it does not use the old primary.
5. **Given** one address or none, **then** Iris behaves as before.

### US2 – Setting up and switching with one command (P1)

`iris database prepare`, `standby`, `status`, `promote`, `rejoin`, `switchover`.

1. `prepare` and `standby` make a working copy of an existing database without stopping the primary, if it already accepts connections from the network.
2. `promote` refuses while the primary still answers, to this node or to another one, and if fewer than half of the Iris nodes answer.
3. `rejoin` replaces the outdated data of the old primary with a fresh copy, and keeps the old data until the copy works.
4. `switchover` swaps the roles without losing data. If the swap does not succeed, the old primary goes on.
5. Every command that changes something first says what it does and asks. `--dry-run` changes nothing.

### US3 – Seeing a missing spare in time (P2)

The dashboard and Self Test show both servers, and warn if the standby does not answer, is more than 60 seconds behind, or is an outdated primary, with the command that helps.

## Requirements

- **FR-001** A server is used only if it is a primary and has the highest timeline that is known for this database.
- **FR-002** Each node stores the highest timeline, and the nodes tell each other. A node starts to use a server only after more than half of the nodes, itself included, have stored that timeline, or after an administrator has promoted it on this node.
- **FR-003** Each new connection is checked. Connections to the server before are not used again after a switch.
- **FR-004** With two addresses a request fails after 5 seconds without a database, not after 30.
- **FR-005** The messages between nodes carry the same authentication as the other cluster messages.
- **FR-006** No password in arguments, output or logs. The login for the replication is derived from `cluster.secret`.
- **FR-007** The commands touch only PostgreSQL clusters in the Debian/Ubuntu layout, and refuse to replace a database that is not a copy of the one of Iris, unless `--replace` is given; its data is kept then.
- **FR-008** The generated KumoMTA policy does not change.

## Limits

- The replication is asynchronous: a crash can lose the last moment.
- Nobody promotes by itself. A later step can use the leader election of Iris for that.
- While a node is cut off but still runs the old primary, its own Iris can go on writing there. `rejoin` discards that.
- Two servers, not more.
- In a cluster of two nodes, the remaining node needs `promote --force`.
