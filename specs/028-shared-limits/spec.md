# Feature Specification: Shared sending limits as a cluster setting

**Branch**: `028-shared-limits` | **Created**: 2026-12-28 | **Status**: Draft

**Input**: "`throughput: cluster_throttles: true` sounds like candidate to be controlled from UI too"

## User story (P1)

An operator warms up new addresses in a cluster whose mail arrives at one node. By default each
node may use only its part of a day's number. They turn on shared limits once for all nodes.

**Acceptance**

1. Given a cluster, when the setting is on and the configuration is applied, then all nodes count
   together, and each may use the whole number of the day.
2. Given a node whose configuration file has `throughput.cluster_throttles`, then the setting stays
   on, and the page says that the file is the reason.
3. Given no cluster, then the setting has no effect, and the page says so.
4. Given several nodes without shared limits, when a warm-up is started, then a warning says that
   each node gets only its part.

## Requirements

- **FR-001**: One setting for all nodes, in Global settings, off by default, audited, in effect
  after Apply config. Clients that do not know it leave it as it is.
- **FR-002**: Without it, the generated policy stays byte-identical.
- **FR-003**: KumoMTA restarts to follow it, one node at a time, without a person doing so.
- **FR-004**: A Redis outage keeps only the mail of a warm-up waiting. Connections are counted
  together only if the configuration file sets a limit for them.
- **FR-006**: Until every node shares the limits, the numbers of a day stay divided.
- **FR-005**: Without Redis nothing is counted together, so a day's number stays divided.

## Success criteria

- **SC-001**: With real KumoMTA on two nodes, one node alone sends the whole number of a day, and
  both together never more.
