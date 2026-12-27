# Feature Specification: Message timeline

**Feature Branch**: `012-message-timeline`
**Created**: 2026-12-27
**Status**: Draft
**Input**: Roadmap brief 012: "Search a message and see its events in order. Today one row is kept per message and the policy drops receptions and retries, because all events share KumoMTA's message id. This needs an event table with its own identity, an opt-in policy change and a storage estimate."

## User Scenarios & Testing

### User Story 1 - Find a message and see its result (Priority: P1)

Support asks "did the mail to anna@example.com arrive?". The operator searches by recipient, sender or message id and sees each message with its result and everything Iris knows about it, in order.

**Why this priority**: It answers the most common question about a mail server, and needs no change to the generated policy.

**Independent Test**: Ingest a delivery, a bounce message and a complaint for one message; search the recipient; the timeline shows all three in order.

**Acceptance Scenarios**:

1. **Given** a delivered message, **When** the operator searches its recipient, **Then** it is listed with its result and time.
2. **Given** a delivered message that was returned later, **When** its timeline is opened, **Then** the delivery and the later bounce message are both shown.
3. **Given** a complaint that names the message, **When** its timeline is opened, **Then** the complaint is shown.
4. **Given** no recipient, sender or message id, **When** a search is sent, **Then** it is refused with an explanation.

---

### User Story 2 - See receptions and retries (Priority: P2)

The operator turns on message details. After Apply, the timeline also shows when a message arrived and every failed attempt with the server's answer. A message that is still waiting can be found too.

**Why this priority**: Explains delays, but costs storage and changes the policy, so the operator must choose it.

**Independent Test**: With details on, send a message to a server that refuses twice and then accepts; the timeline shows reception, two failures and the delivery.

**Acceptance Scenarios**:

1. **Given** details are off, **When** the policy is generated, **Then** it is byte-identical to the policy of the previous version.
2. **Given** details are on and applied, **When** a message is retried, **Then** each attempt appears once with its number, answer and sending IP name.
3. **Given** a retry arrives before the final result, **When** the result arrives, **Then** it is stored as the result; the retry never takes its place.
4. **Given** the same event arrives twice, **When** it is stored, **Then** it appears once.
5. **Given** details are off, **When** a timeline is shown, **Then** it says that receptions and retries are not recorded and where to turn that on.

---

### User Story 3 - Know the cost first (Priority: P2)

Before turning details on, the operator sees how much space they will take per day, and until when they are kept.

**Why this priority**: The event log can become the largest table.

**Independent Test**: With a known number of messages per day, the estimate equals that number times the documented size per event.

**Acceptance Scenarios**:

1. **Given** a week of mail, **When** the setting is shown, **Then** it states messages per day, the expected size per day, and the size at the end of the retention time.
2. **Given** a retention policy for message events, **When** it runs, **Then** only events older than that are removed.

### Edge Cases

- A message with several events in one second keeps their real order.
- An administrator's "retry now" produces an event that today would be stored as the message's result. It must not be.
- Search for a very common sender stays fast because the time range is limited.
- Compressed old events can still be read.
- Nodes that still run the previous version during an upgrade keep storing results.

## Requirements

### Functional Requirements

- **FR-001**: Iris MUST offer a search by recipient, sender or message id within a time range of at most 90 days; the default is the last 7 days.
- **FR-002**: At least one of recipient, sender and message id MUST be given. Letter case MUST NOT matter for addresses.
- **FR-003**: A timeline MUST show all recorded events of a message in order: reception, attempts, result, bounce messages, complaints.
- **FR-004**: Events that are not a final result (reception, temporary failure, delay, requeue, transfer) MUST be stored separately and never as the message's result.
- **FR-005**: Every event MUST be stored once, however often it is received.
- **FR-006**: Recording receptions and retries MUST be a setting that is off by default and takes effect with Apply config.
- **FR-007**: With the setting off, the generated policy MUST be byte-identical to before, and so MUST its revision.
- **FR-008**: The setting MUST be shown with an estimate of the space needed.
- **FR-009**: Message events MUST have their own retention policy, 30 days by default.
- **FR-010**: Search and timeline MUST need the permission to read mail.

### Key Entities

- **Message**: what KumoMTA identifies by one id: sender, recipient, result.
- **Message event**: one thing that happened to a message, with time, attempt, answer and node.

## Success Criteria

- **SC-001**: An operator finds a message by its recipient in under 2 seconds with 10 million recorded messages.
- **SC-002**: With details on, 100% of attempts of a test message appear once and in order.
- **SC-003**: The real size of events differs from the estimate by less than 50%.
- **SC-004**: An unconfigured installation generates the same policy as before.

## Assumptions

- One KumoMTA message has one recipient, which is how its records are written.
- Complaints name the message only if signed return addresses (VERP) are on; otherwise they are not linked.
- Message content is not stored.
- Seeing events of all nodes needs nothing new: they share one stream.
