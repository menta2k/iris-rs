# Feature Specification: Node maintenance and rolling deployment

**Feature Branch**: `017-node-maintenance`
**Created**: 2026-12-27
**Status**: Draft
**Input**: Roadmap brief 017: "Drain a node, apply node by node, stop on failure. Needs 011."

## User Scenarios & Testing

### User Story 1 - Take a node out of service without losing mail (Priority: P1)

Before an update of the operating system, the operator sets a node to maintenance. It stops accepting mail, sends what it has, and Iris says when it is empty.

**Why this priority**: Today a node can only be switched off, with its waiting mail on it.

**Independent Test**: With waiting mail on one of three nodes, start maintenance: new connections get a temporary refusal, waiting mail is still sent, and the state becomes "empty".

**Acceptance Scenarios**:

1. **Given** a node in maintenance, **When** a server delivers mail to it, **Then** it is refused with a temporary error, so that the sender tries elsewhere or later.
2. **Given** a node in maintenance, **When** it has waiting mail, **Then** it keeps sending, and the page shows how much is left.
3. **Given** the node is empty, **When** the page is opened, **Then** it says that the node can be switched off.
4. **Given** maintenance ends, **When** a server connects, **Then** mail is accepted again within 30 seconds, without a restart.
5. **Given** the last node that accepts mail, **When** maintenance is requested, **Then** the operator is warned and has to confirm.
6. **Given** a load balancer that checks each node, **When** maintenance starts, **Then** the node's check reports it as not available.

---

### User Story 2 - Apply node by node (Priority: P1)

The operator applies a configuration one node at a time. Iris checks each node before continuing and stops at the first problem, so that the other nodes keep working with the old one.

**Why this priority**: A configuration that kumod does not accept reaches all nodes at once today.

**Independent Test**: Apply a configuration that fails on the first node: the others keep the old one.

**Acceptance Scenarios**:

1. **Given** three nodes, **When** a configuration is applied node by node, **Then** the second starts only after the first has it and its kumod answers for 30 seconds.
2. **Given** a node fails, **When** the deployment runs, **Then** it stops, says which node and why, and later nodes keep the old configuration.
3. **Given** a stopped deployment, **When** the operator chooses, **Then** they can try again, continue with the rest, or go back to the previous version.
4. **Given** a running deployment, **When** another Apply is requested, **Then** it is refused until the deployment is finished or cancelled.
5. **Given** the usual Apply, **When** it is used, **Then** it works as before.

### Edge Cases

- The leader changes during a deployment: it continues.
- A node is in maintenance: it takes part, because it needs the configuration when it returns.
- A node is switched off: it is skipped with a note and gets the configuration when it returns, if it was in maintenance; otherwise the deployment stops.
- A node restarts during its turn.
- Single node: maintenance and node by node are not offered.

## Requirements

### Functional Requirements

- **FR-001**: Maintenance MUST make a node refuse new mail with a temporary error, without restarting kumod and without stopping delivery.
- **FR-002**: Iris MUST show per node: in service, draining with number of messages, or empty.
- **FR-003**: Maintenance MUST survive restarts and change nothing on other nodes.
- **FR-004**: Taking the last node in service out MUST need a confirmation.
- **FR-005**: Each node MUST offer a check for load balancers that fails in maintenance and when kumod does not answer.
- **FR-006**: Apply MUST offer "node by node", with an order and a waiting time.
- **FR-007**: A deployment MUST stop when a node does not have the configuration within 5 minutes, reports an error, or its kumod does not answer.
- **FR-008**: A stopped deployment MUST be continued, repeated or cancelled only by an operator.
- **FR-009**: All steps MUST be recorded with time and visible, and starting, stopping and resolving audited.
- **FR-010**: Without maintenance, the generated policy MUST be byte-identical to before.

### Key Entities

- **Maintenance**: state of a node, since when, by whom, why.
- **Deployment**: one configuration version going through the nodes in order.

## Success Criteria

- **SC-001**: No message is lost in 100% of maintenance tests.
- **SC-002**: A configuration that breaks the first node never reaches a second one.
- **SC-003**: A deployment on three healthy nodes takes under 3 minutes with the default waiting time.

## Assumptions

- Waiting mail is not moved to other nodes. KumoMTA can do that only if the nodes' administration ports are reachable from each other, which Iris does not set up.
- Senders have more than one address to deliver to, or try again later.
