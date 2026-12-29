# Feature Specification: Automatic switch of the database

**Feature Branch**: `033-automatic-switch`
**Created**: 2026-12-29
**Status**: Accepted (plan approved)
**Builds on**: spec 032

## Why

With spec 032 a person has to run `promote` when the node with the database is lost. With a PostgreSQL on each of three Iris nodes, the leader of the Iris cluster can do it, and no other service is needed.

The database does not follow every change of the leader: a restart of Iris also changes the leader, and each move of the database interrupts all nodes. The leader decides, and moves it only if the primary is lost.

## User stories

### US1 – The database moves by itself (P1)

1. **Given** three servers and the automatic switch on, **when** the primary is lost for 15 seconds, **then** the leader promotes a standby, and every node with a majority works again without a person.
2. **Given** any single loss, **then** no confirmed write is missing afterwards.
3. **Given** a primary that is away for less than 15 seconds, **then** nothing is switched.
4. **Given** a primary that only the leader does not reach, **then** nothing is switched. **Given** one that most nodes do not reach but a standby does, **then** it can confirm nothing any more once the switch has begun.
5. **Given** two of three nodes are lost, **then** nothing is switched.

### US2 – The old server repairs itself (P1)

1. **When** a server returns as an outdated primary, **then** it follows the new one without a person. It fetches the differences, or everything if that is not possible.
2. **When** a standby has lost its connection for good, **then** it is repaired the same way.
3. Iris gets no root rights for it, only the right to start this one repair on its own node.

### US3 – Control and visibility (P2)

1. `iris database auto on|off|status`. It is off until somebody turns it on. It can only be turned on with three servers, each with the helper, and all in sync.
2. The dashboard and Self Test show all three servers, whether the switch is on, and why it could not work now.
3. An alert tells about every switch and every repair that failed.
4. `switchover` and `promote` also work with three servers.

## Requirements

- **FR-001** Three servers at most, one per Iris node. With two servers only the manual switch.
- **FR-002** With the automatic switch on, a write is confirmed only when one standby has stored it.
- **FR-003** Only the leader switches, and only with a majority. The decision is an entry in the election log with a number that rises by one, before anything is promoted. A new leader finishes a decision that it finds; it never makes another one for the same number.
- **FR-004** Order of a switch: disconnect **both** standbys from the old primary; wait until both have applied everything that they have **stored**, because a stored write may be confirmed; compare; decide; promote; let the other one follow. If one of the two does not answer, nothing is switched.
- **FR-005** Standbys are compared first by the timeline of their data, then by position. The timeline is a row that each new primary writes, and that a standby has confirmed, before Iris uses the server. It is in a schema that the login of Iris cannot change.
- **FR-006** An outdated primary is not used, as in spec 032, and is repaired only once the new primary works.
- **FR-007** After a planned or automatic switch the leader role moves to the node of the primary, if that node is healthy. This never triggers a switch.
- **FR-008** The repair runs as root through a systemd socket with a fixed task and without arguments. The new primary is read from the decision that the node has stored, not from the caller. It reads a copy of the configuration that only root can change.
- **FR-009** A cluster whose nodes do not all have this version cannot turn it on, because an older node cannot read the new entries of the log.
- **FR-010** The generated KumoMTA policy does not change.

- **FR-011** While a decided switch is not complete, no node uses any server.
- **FR-012** With the automatic switch on, a node that last had a majority 14 seconds ago stops using the database, also its own. This is checked at each use of a connection.
- **FR-013** Before the leader changes a server, it writes an entry into the log, so that no earlier decision can still be stored later. It does this after it has connected to the standby, and the next leader first ends all such sessions. So a leader that was frozen cannot change a standby later.
- **FR-014** The decision names the timeline of the primary before. A server is promoted only while it is detached and has the data of that timeline. If somebody has promoted another server meanwhile, the automatic switch goes off instead.
- **FR-015** A repair that was interrupted at any step is continued. Data that is a mix of two servers cannot be started.

## Prototype

Three servers with PostgreSQL 16, writers on four machines, 20 failures (power, crash, cut off, frozen, only partly reachable, two losses in a row) with 21 switches: 21,053 confirmed writes, none missing on any server. A switch took 0.8 seconds after the waiting time. Every return worked with `pg_rewind`, in 3 to 5 seconds.

## Limits

- With only one of three servers left, writes wait. Mail goes on.
- Three times the disk space.
- PostgreSQL 15 or later: earlier versions cannot give the right to change where a standby connects to.
