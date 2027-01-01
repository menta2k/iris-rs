# Feature Specification: Move waiting mail to another group

**Feature Branch**: `052-move-waiting-mail`
**Created**: 2027-01-01
**Status**: Draft
**Input**: User description: "On the Queues page an operator can move the mail that is waiting in a queue to another VMTA group or VMTA, so that it is sent from other addresses, without a shell on the node."

## Background

A receiver deferred mail from new sending addresses that had no history with it ("421 4.7.0 … temporarily deferred"). The operator added a routing rule that sends that domain through a group of established addresses. The rule changed new mail only: a route is chosen once, when a message arrives, so the mail already waiting kept retrying from the deferred addresses.

The only way to move it was a command on the node. Two things went wrong on the way:

- The target group could not be used, because one of its sending addresses was saved with a network mask. The moved messages left the queues, stayed on disk only, and were sent only after the mail server was restarted. Until then nothing in Iris showed where they were.
- Nothing in Iris recorded that a move had happened.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Move the waiting mail of one queue to another group (Priority: P1)

An operator sees on the Queues page that mail for a domain waits because the receiver defers the addresses it is sent from. They choose "Move waiting mail" on that queue, pick another group or single sending address from the existing ones, see how many messages will move, and confirm. The messages are tried at once from the new addresses.

**Why this priority**: This is the whole need. Without it the operator waits for hours, bounces the mail, or uses a shell on the node.

**Independent Test**: Let mail wait in a queue of group A because the receiver defers it, move it to group B, and see it delivered from the addresses of group B and gone from the queue of group A.

**Acceptance Scenarios**:

1. **Given** a queue with waiting mail, **When** the operator opens "Move waiting mail", **Then** they see the queue, the number of waiting messages, the group it uses now, and a list of the other groups and single sending addresses that are enabled.
2. **Given** a chosen target, **When** the operator confirms, **Then** the waiting messages leave the old queue, are tried at once from the target, and the Queues page shows the move in progress and then its result.
3. **Given** mail that used the default route (no rule matched), **When** it is moved, **Then** it moves like any other waiting mail.
4. **Given** a move, **When** new mail for the same domain arrives, **Then** it is routed by the routing rules as before; the move changes waiting mail only, and the dialog says so.
5. **Given** a queue that is suspended, **When** its mail is moved, **Then** the mail moves and the old queue's suspension stays as it is.

---

### User Story 2 - A move never makes mail disappear (Priority: P1)

Before anything is moved, Iris checks that the mail server can use the target. After the move, Iris compares what left with what arrived. If messages did not arrive, the operator is told how many, on which node, and what to do; they are not left to find out from missing mail.

**Why this priority**: The first manual move in production put 108 messages where neither the Queues page nor Mail Logs showed them, until a restart. A move that can lose sight of mail is worse than no move.

**Independent Test**: Make a group unusable for the mail server, try to move mail into it and see the move refused with the reason, with all mail still in its queue.

**Acceptance Scenarios**:

1. **Given** a target the mail server cannot use, **When** the operator confirms a move, **Then** nothing is moved and the reason is shown in plain words, naming what has to be corrected.
2. **Given** a target that is disabled, empty, or the group the mail already uses, **When** the dialog opens, **Then** that target is not offered, or is offered as not available with the reason.
3. **Given** a move after which fewer messages are in the target or finished than left the source, **When** the move ends, **Then** its result says how many are unaccounted for and on which node, keeps saying so until they are accounted for, and raises an alert.
4. **Given** the configuration on a node is not the applied one, **When** a move is asked for, **Then** it is refused for that node with the reason, and proceeds on the others only if the operator confirms that.

---

### User Story 3 - Move all of one provider's mail in one action (Priority: P2)

A provider receives mail under many domains. The operator chooses "Move waiting mail" for the provider and moves the waiting mail of all its domains at once.

**Why this priority**: In the production case the rule and the move covered one domain; mail for the provider's eight other domains kept being deferred. It is a convenience on top of story 1, which can be repeated per queue.

**Independent Test**: Let mail wait for three domains of one provider, move by provider, and see all three queues emptied into the target.

**Acceptance Scenarios**:

1. **Given** waiting mail for several domains of one provider, **When** the operator moves by provider, **Then** the dialog lists each queue with its count and the total, and one confirmation moves them all.
2. **Given** queues of that provider that already use the target, **When** moving by provider, **Then** they are left out and the dialog says so.
3. **Given** one of the queues fails to move, **When** the move ends, **Then** the result names each queue with its outcome; the others are not undone.

---

### User Story 4 - A move is visible afterwards (Priority: P2)

Anyone who later looks at a moved message, or at what happened on the system, can see that it was moved, by whom, from which group to which, and why.

**Why this priority**: A message that left from other addresses than its routing rule says is otherwise unexplainable.

**Independent Test**: Move a queue, then find the move in the audit log and on the investigation page of one of its messages.

**Acceptance Scenarios**:

1. **Given** a finished move, **When** the audit log is read, **Then** it has one entry with who, when, source queue or provider, target, reason, and the counts.
2. **Given** a moved message, **When** its investigation page is opened, **Then** the timeline has "Moved by an administrator" with the group before and after, and the group shown for delivery is the one it actually left from.
3. **Given** Mail Logs, **When** filtered for moved mail, **Then** the moved messages are listed.
4. **Given** the Queues page, **When** a move ran in the last 24 hours, **Then** the page shows it with its result.

---

### User Story 5 - Release a large backlog gradually (Priority: P3)

When many messages wait, the operator can move them in parts, so the target addresses do not send them all in the same minute.

**Why this priority**: A spike from established addresses can earn the same deferral. With small backlogs it does not matter, and the operator can already suspend the target queue by hand.

**Independent Test**: Move 1,000 waiting messages with a limit of 100 per five minutes and see them leave in ten parts.

**Acceptance Scenarios**:

1. **Given** the move dialog, **When** more than a set number of messages would move, **Then** the dialog suggests moving in parts and shows how long that takes.
2. **Given** a move in parts, **When** it runs, **Then** the Queues page shows how many are moved and how many remain, and the operator can stop it; what has not moved stays in its queue.

### Edge Cases

- Mail arrives in the source queue while the move runs: it is moved too if it arrives before the move of that queue ends; later mail is routed by the rules.
- The same move is asked for twice (double click, two operators): the second is refused while the first runs.
- A node is unreachable: the move runs on the reachable nodes and the result names the node that was left out, with its waiting count if known.
- The target is deleted or disabled while a move in parts runs: the move stops and what has not moved stays in its queue.
- The target pins each recipient domain or sender to one address: the moved mail follows the same pinning as new mail for that group.
- Mail of inbound routes, and bounce handling queues, are not offered for a move.
- A message expires or is delivered between the count and the move: the result counts what actually moved.
- The move is asked for by API key: same permission, and the audit entry names the key.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: The Queues page MUST offer "Move waiting mail" for a queue of outbound mail, to users who may do the other queue actions (suspend, bounce, retry).
- **FR-002**: The operator MUST be able to choose the target from the enabled groups and single sending addresses, except the one the mail uses now.
- **FR-003**: Before confirming, the operator MUST see the number of messages that would move, per queue and in total, and a statement that only waiting mail is affected, not the routing of new mail.
- **FR-004**: Before moving anything, the system MUST verify on every node concerned that the mail server can use the target, and MUST refuse the move with the reason if it cannot.
- **FR-005**: After a confirmed move, the moved messages MUST be tried without waiting for their next scheduled attempt, unless the move is in parts.
- **FR-006**: The move MUST run on every cluster node that holds such mail, and its result MUST be reported per node.
- **FR-007**: The system MUST compare the number of messages that left the source with those that arrived in the target or finished, and MUST report and alert on any difference, per node, until it is resolved.
- **FR-008**: The operator MUST be able to move, in one action, the waiting mail of all domains of one provider known to Iris.
- **FR-009**: A reason MUST be asked for (with a sensible default) and stored with the move.
- **FR-010**: Each move MUST be written to the audit log with who, when, source, target, reason and counts.
- **FR-011**: A moved message MUST show in its timeline that it was moved by an administrator, from which group to which; Message Search, Mail Logs and the investigation page MUST show the group it was actually sent from.
- **FR-012**: Mail Logs MUST be able to list moved messages.
- **FR-013**: The Queues page MUST show moves that are running and those of the last 24 hours, with their results.
- **FR-014**: The operator MUST be able to move a backlog in parts, with a number of messages per interval, see the progress, and stop it.
- **FR-015**: While a move of a queue runs, a second move of the same queue MUST be refused.
- **FR-016**: Queues of inbound routes and of bounce handling MUST NOT be movable.
- **FR-017**: A move MUST NOT change routing rules, groups, or any other configuration, and MUST NOT require "Apply config".
- **FR-018**: The same action MUST be available through the API with the same checks.

### Key Entities

- **Move**: one request to move waiting mail: who asked, when, the source (one queue, or a provider), the target group or sending address, the reason, whether in parts and at what rate, its state (checking, running, finished, stopped, failed) and the counts per node and queue (found, moved, arrived, unaccounted for).
- **Queue**: waiting mail for one recipient domain sent through one group, as shown on the Queues page.
- **Target**: an enabled group or single sending address.
- **Provider**: the set of recipient domains that Iris counts as one receiver.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: An operator moves the waiting mail of a queue to another group in under one minute, from the Queues page, without a shell.
- **SC-002**: In the production case that led to this feature (172 messages deferred for a provider's main domain, 19 more for eight of its other domains), one action moves all of them.
- **SC-003**: A move into a target the mail server cannot use moves no message, in every tested case, and tells the operator what to correct.
- **SC-004**: After every move, each message that left the source is delivered, bounced, waiting in the target, or reported as unaccounted for; none is neither.
- **SC-005**: For any moved message, the investigation page answers "why did this leave from these addresses" without other sources.
- **SC-006**: Moving 10,000 waiting messages does not stop the node from accepting and sending other mail.

## Assumptions

- The mail server can move waiting messages between groups and reports each moved message; this was tried on a test installation on 2027-01-01 and worked, and the failure case (target not usable) was reproduced there too.
- The target is chosen by the operator. Iris does not suggest one and does not judge whether its addresses are established with the receiver, beyond showing its warm-up state if there is one.
- "Provider" uses the list of providers and their domains that Iris already has for statistics. Domains not in that list are moved per queue.
- Moving does not reset a message's age: the maximum retry time counts from when it first arrived.
- Re-evaluating routing rules for waiting mail automatically (for example after a rule change) is out of scope; so is moving single messages.
- The default for moving in parts is off; the dialog suggests it above 1,000 messages.
- Saving a sending address with a mask is prevented separately (fix `fix/vmta-address-check`); this feature still checks the target, because other things can make a group unusable.

## As built

Tried against a real mail server on 2027-01-01: deferred mail moved and was delivered from the other group at once; an unusable target was refused with the mail left in place; all queues of one provider moved in one action; and when the mail server could not use the target behind Iris' back, the move ended as "Check needed" with the number of messages that did not arrive.

Differences from the requirements above:

- **FR-004**: the mail server offers no way to ask whether it can use a group. Iris checks what it knows itself (the group, its VMTAs and their addresses) and refuses the move unless the saved configuration is applied on every node. What only the mail server knows is caught by the count afterwards.
- **A single VMTA as target** is offered only when a routing rule or the default route already sends to it; the mail server knows a single VMTA as a target only then. Found in the trial.
- **A queue whose name has fewer parts than another queue with mail on the same node** (no group, no campaign, or no routing domain where the other has one) is not movable, because the mail server would move the other one too. A group that pins messages to its addresses is not a target yet.
- **FR-007**: arrivals are counted per queue, not per node, because the mail server's log names the node differently. Every message that was found must be seen arriving; new mail for the old group does not count. Messages delivered or bounced in the moment of the move count as not arrived; the warning says so. The warning stays on the Queues page; there is no separate alert rule.
- **FR-014 / User Story 5 (moving in parts) is not built.** A large backlog can be held back by suspending the new queue before the move.
- **US2 scenario 4**: while any node does not use the applied configuration, the whole move is refused; there is no "proceed on the others".
- A move that did not end well when the page answered is looked at again for ten minutes and its end is written to the audit log; after that it is counted again when the Queues page is opened, for an hour.
- Listing what can be moved reads all queues; with tens of thousands of queues this is slow.
- The group shown on the investigation page follows a move only when "Record how messages were handled" is on.
- Every node needs this version before a move is used.
