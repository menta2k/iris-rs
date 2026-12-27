# Feature Specification: Queue management

**Feature Branch**: `014-queue-management`
**Created**: 2026-12-27
**Status**: Draft
**Input**: Roadmap brief 014: "Queues across all nodes with age, growth, last error and retry. Extends the existing queue list and its suspend, resume and bounce actions."

## User Scenarios & Testing

### User Story 1 - Queue actions do what they say (Priority: P1)

The operator suspends a queue, and it stays suspended until they resume it or the chosen time is over. Bouncing a queue discards the mail in it and nothing that arrives later.

**Why this priority**: Both are wrong today. KumoMTA ends a suspension after 5 minutes unless told otherwise, and keeps bouncing new mail for 5 minutes. Iris says neither. The actions are also not in the audit log.

**Independent Test**: Suspend; after more than 5 minutes and after a restart of kumod nothing was sent. Bounce; a message sent 5 seconds later is delivered.

**Acceptance Scenarios**:

1. **Given** a queue suspended until resumed, **When** kumod restarts, **Then** it is suspended again within 30 seconds.
2. **Given** a queue suspended for one hour, **When** the hour is over, **Then** mail is sent again.
3. **Given** a bounced queue, **When** new mail for it arrives after the action, **Then** it is sent normally.
4. **Given** any queue action, **When** it was done, **Then** the audit log names who, what and the result per node.

---

### User Story 2 - See the queues of all nodes (Priority: P1)

One list shows every queue of every node with its size, whether it grows, how old its mail is, when the next attempt is and whether it is suspended.

**Why this priority**: Today the page shows only the node that happens to answer.

**Independent Test**: Three nodes with different queues; the list on any node shows all three.

**Acceptance Scenarios**:

1. **Given** a cluster, **When** the page is opened on any node, **Then** queues of all nodes are listed, together and per node.
2. **Given** a node that cannot be reached, **When** the page is shown, **Then** it says since when its numbers are old.
3. **Given** a queue that grew over the last hour, **When** it is listed, **Then** its growth is shown.
4. **Given** many queues, **When** the operator filters by domain, pool or node, **Then** only matching ones are shown.

---

### User Story 3 - Retry now and see why (Priority: P2)

After a receiver fixed its problem, the operator retries a queue at once, on all nodes. Before that they look at the last error and at waiting messages.

**Why this priority**: Saves waiting for hours of backoff.

**Independent Test**: A queue with failed mail and a receiver that works again: after "Retry now" the mail is delivered within seconds.

**Acceptance Scenarios**:

1. **Given** waiting mail, **When** "Retry now" is used, **Then** all of it is attempted at once and its result is recorded correctly.
2. **Given** message details are on, **When** a queue is opened, **Then** the last answers of the server are listed; with details off, the page says how to record them.
3. **Given** a queue on three nodes, **When** an action is done for all, **Then** the result is shown per node.

### Edge Cases

- A queue name without a domain, tenant or campaign would match everything and is refused.
- A node is down during an action: it is reported as not done and does not happen hours later.
- Thousands of queues: details are fetched for the largest only.
- Single node without a cluster works the same.

## Requirements

### Functional Requirements

- **FR-001**: A suspension MUST last until resumed, or for a chosen time, and survive restarts of kumod and Iris.
- **FR-002**: Bouncing MUST NOT affect mail that arrives later than 5 seconds after it.
- **FR-003**: Every queue action MUST be audited with its result per node.
- **FR-004**: Iris MUST list the queues of all nodes with size, growth in the last hour, age of the oldest known message, next attempt and suspension.
- **FR-005**: Numbers MUST NOT be older than 60 seconds, or be marked as old.
- **FR-006**: "Retry now" MUST make all waiting messages of a queue due.
- **FR-007**: Actions MUST be possible for one node or all, with a result per node within 10 seconds.
- **FR-008**: A command that a node did not take within 60 seconds MUST expire.
- **FR-009**: Existing API calls MUST keep working.

### Key Entities

- **Queue state**: a queue on one node as last seen.
- **Suspension**: what the operator wants: queue, node or all, end, reason.
- **Node command**: a one-time action for one node, with its result.

## Success Criteria

- **SC-001**: 100% of suspended queues send nothing until resumed, across restarts.
- **SC-002**: All queues of a three-node cluster are visible on one page within 60 seconds.
- **SC-003**: An action for all nodes shows its results within 10 seconds.

## Assumptions

- KumoMTA's administration interface listens on each node's own address only; therefore each node's Iris acts for its kumod.
- An action is for exactly the queue that is shown (research D8). The one exception is a retry of a queue without a pool.
