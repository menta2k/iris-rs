# Feature Specification: Valkey balances itself, and both clusters on Cluster Health

**Feature Branch**: `034-valkey-health`
**Created**: 2026-12-29
**Status**: Accepted

## Why

After a node was away, Valkey goes on, but another node then holds two of the three main instances. If that one is lost next, Valkey stops. Until now somebody had to run `valkey-cli -p 7379 cluster failover` on the returned node. And nobody could see it: Cluster Health showed neither Valkey nor the database servers.

## User stories

### US1 – Iris balances Valkey (P1)

1. **Given** a node with two main instances and another with none, **when** all members answer and this has lasted a minute, **then** the leader makes a copy on the empty node a main instance.
2. **Given** a member that does not answer, a copy that is not connected to its main instance, or a cluster that is not `ok`, **then** Iris changes nothing.
3. **Given** a balanced cluster, a cluster with fewer than three servers, or a single Valkey, **then** Iris changes nothing.
4. **Given** an attempt that had no effect, **then** the next one comes after five minutes at the earliest.
5. No event is lost by it.

### US2 – Seeing both clusters (P1)

Cluster Health shows the database servers, as the dashboard does, and each member of the Valkey cluster: main instance or copy, of which one, whether it answers, and whether the cluster would survive the loss of a node. Self Test has the same checks.

## Requirements

- **FR-001** Only the leader acts. Each node looks at Valkey itself, every 10 seconds, so the page also works without the database.
- **FR-002** Only `CLUSTER FAILOVER` without `FORCE` or `TAKEOVER` is used: the main instance waits until the copy has everything.
- **FR-003** `GET /cluster/valkey` needs `cluster:read` and never contains the password.
- **FR-004** Two instances belong to the same server if they have the same IP address.
- **FR-005** With one Valkey nothing is shown and nothing changes.

## Not included

Creating the cluster, replacing a member, and moving hash slots.
