# Feature Specification: Runtime reliability

**Feature Branch**: `009-runtime-reliability`

**Created**: 2026-12-26

**Status**: Draft

**Input**: Functional review of iris-rs, section 2 ("Important existing functionality gaps") and the reviewer's recommended `009-runtime-reliability` scope, verified against the code on 2026-12-26.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - A bounced address is always suppressed, and visible (Priority: P1)

An operator relies on Iris to stop mailing addresses that hard-bounced. Every hard bounce must end as a suppression, even if part of the system fails midway, and the operator must see it on the Suppressions page and be able to remove it.

**Why this priority**: Repeatedly mailing dead addresses damages sender reputation. Today a failure at the wrong moment loses the suppression for good, and suppressions from delivery logs never appear on the Suppressions page, so nobody can review or remove them.

**Independent Test**: Feed a hard bounce while the fast lookup store is unavailable, restore it, and confirm the address is listed, is rejected at submission, and can be removed.

**Acceptance Scenarios**:

1. **Given** a healthy system, **When** a hard bounce arrives, **Then** the address is on the Suppressions page with its reason and source, and new mail to it is rejected.
2. **Given** the fast lookup store fails while a bounce is processed, **When** it recovers, **Then** the suppression is enforced with no operator action.
3. **Given** the same bounce event is delivered twice, **When** both are processed, **Then** there is one mail record, one bounce message and one suppression.
4. **Given** the fast lookup store lost all its data, **When** it returns empty, **Then** every active suppression is enforced again.
5. **Given** addresses suppressed by an earlier version that are missing from the page, **When** the new version starts, **Then** they appear on the page and stay enforced.
6. **Given** an operator removes a suppression while the fast lookup store is down, **When** it recovers, **Then** mail to that address is accepted.
7. **Given** a message is rejected because the sending IP is blocklisted or the content looks like spam, **When** it is processed, **Then** the bounce is recorded with its cause and the recipient is not suppressed.

---

### User Story 2 - Processing resumes by itself after an outage (Priority: P1)

An operator restarts or loses the event store. Iris continues as soon as it is back, whichever component started first.

**Why this priority**: If the event store is unavailable when Iris starts, log and bounce processing stay off until someone restarts Iris, with only one log line as warning.

**Independent Test**: Start Iris with the event store stopped, start the store, and confirm queued events are processed without restarting Iris.

**Acceptance Scenarios**:

1. **Given** the event store is down at startup, **When** it comes up, **Then** log and bounce processing start automatically.
2. **Given** processing is running, **When** the event store stops and returns, **Then** processing resumes and no event is lost.
3. **Given** a bounce event failed on a temporary error, **When** the cause clears, **Then** the event is retried and completes.
4. **Given** an event can never be processed, **When** it is read, **Then** it is set aside for inspection and does not block or repeat forever.
5. **Given** a long outage, **When** the operator opens Worker Errors, **Then** it shows the outage without thousands of identical rows.

---

### User Story 3 - Saved settings take effect (Priority: P2)

An administrator changes a global setting and Iris follows it on every node. The page says when it takes effect.

**Why this priority**: The Global Settings values are saved but nothing reads them, so an administrator who turns automatic suppression off still gets automatic suppression.

**Independent Test**: Turn off automatic hard-bounce suppression, feed a hard bounce, and confirm no suppression is created and no restart was needed.

**Acceptance Scenarios**:

1. **Given** automatic suppression is on, **When** it is turned off, **Then** hard bounces within the stated delay create no suppression on any node.
2. **Given** a suppression duration of 30 days, **When** a hard bounce arrives, **Then** the suppression expires after 30 days; with 0 it never expires.
3. **Given** a soft-bounce threshold of 3, **When** an address fails softly three times with no delivery in between, **Then** it is suppressed.
4. **Given** feedback verification is required globally, **When** a complaint arrives from an unverified source, **Then** it is recorded but suppresses nobody.
5. **Given** the settings cannot be read temporarily, **When** events arrive, **Then** the last known settings are used.
6. **Given** the bounce domain is changed, **When** it is saved, **Then** the page says it needs Apply config, and the preview shows the change.

---

### User Story 4 - See whether background processing is healthy (Priority: P2)

An operator opens one page and sees, for every node, which workers run, when each last made progress, and how much is waiting.

**Why this priority**: Without it, the failures above are silent until customers notice.

**Independent Test**: Stop the event store and confirm the page marks the affected workers as unhealthy and names the reason, then clears it after recovery.

**Acceptance Scenarios**:

1. **Given** a healthy cluster, **When** the operator opens Workers, **Then** each node's workers are listed as running with a recent heartbeat.
2. **Given** a worker cannot reach the event store, **When** the page refreshes, **Then** it shows "waiting" with the reason and retry count.
3. **Given** a worker hangs or its node dies, **When** its heartbeat is over 60 seconds old, **Then** it shows "stalled".
4. **Given** events are piling up, **When** the operator looks at the page, **Then** it shows waiting events, unacknowledged events and the age of the oldest.
5. **Given** any worker is unhealthy, **When** the operator opens the Dashboard, **Then** a warning links to the Workers page.

### Edge Cases

- An automatic suppression must not shorten or replace a manual or longer one.
- An address with several suppressions (different mail classes) stays enforced until the last one is removed or expires.
- Two nodes processing the same event at once must still produce one record.
- Both the database and the event store are down at startup.
- Settings values out of range (negative duration or threshold) are rejected on save.
- Nodes on the old and new version run together during a rolling upgrade.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: Recording a bounce and recording its suppression MUST succeed or fail together.
- **FR-002**: All suppressions, automatic or manual, MUST be in one durable list, which is the source of truth.
- **FR-003**: The fast lookup used at submission MUST converge to the durable list after any failure, including total loss of its data, without operator action.
- **FR-004**: Suppressions that exist only in the fast lookup from earlier versions MUST be imported into the durable list and MUST stay enforced throughout.
- **FR-005**: An automatic suppression MUST NOT shorten, replace or relabel a manual or longer-lasting one.
- **FR-006**: Processing an event more than once MUST have the same result as processing it once, for logs and bounce messages.
- **FR-007**: Every worker MUST start and recover without an Iris restart, retrying with an increasing delay of at most 30 seconds.
- **FR-008**: Temporarily failed events MUST be retried; events that can never succeed MUST be set aside with the reason.
- **FR-009**: Events produced before Iris first connects MUST be processed.
- **FR-010**: Automatic suppression, suppression duration, soft-bounce threshold and feedback verification MUST take effect on every node within 10 seconds of saving, without a restart.
- **FR-011**: A saved bounce domain MUST be used for bounce return addresses at the next Apply config, when signed return addresses are enabled.
- **FR-012**: The settings page MUST state for each setting when it takes effect.
- **FR-013**: Settings MUST be validated on save, and changes MUST be audited with old and new values.
- **FR-014**: Each worker's state, last heartbeat, last success, restart count and last error MUST be visible per node.
- **FR-015**: Waiting events, unacknowledged events and oldest event age MUST be visible and available to external monitoring.
- **FR-016**: A continuing failure MUST NOT write a new error record on every retry.
- **FR-017**: With default settings, the generated mail policy MUST be byte-identical to the previous version.
- **FR-018**: Only a permanent rejection caused by the recipient (unknown, disabled or invalid address, or a domain that does not exist) MUST suppress the recipient at once. Rejections caused by the sender MUST NOT suppress or count towards the soft-bounce threshold. Rejections with an unclear cause MUST count as soft bounces.

### Key Entities

- **Suppression**: address, mail class, reason, source, expiry. The durable truth.
- **Pending lookup update**: an address whose fast lookup entry may be out of date.
- **Soft-bounce count**: consecutive soft failures of an address since its last delivery.
- **Worker status**: node, worker, state, heartbeat, last success, restarts, last error.
- **Global settings**: the operator's saved values, now read by the workers.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: In fault tests that interrupt processing at every step, 100% of hard bounces end as exactly one enforced, visible suppression.
- **SC-002**: Processing resumes within 60 seconds of the event store returning, in every start order, with no restart.
- **SC-003**: No event is lost in a 10-minute event store or database outage.
- **SC-004**: A settings change is effective on all nodes within 10 seconds.
- **SC-005**: An operator can identify a stopped or stalled worker within 90 seconds, from one page.
- **SC-006**: A 10-minute outage adds no more than 5 rows per worker to Worker Errors.
- **SC-007**: Default generated policy is unchanged, byte for byte.

## Assumptions

- **Behavior change to announce**: automatic bounce suppressions are permanent today although the settings page says 30 days. After this change new ones follow the setting. Imported ones keep the expiry they have, usually none. Complaint suppressions stay permanent.
- In this spec a "hard bounce" is a permanent rejection caused by the recipient (FR-018), as the owner decided on 2026-12-26. Today any permanent rejection suppresses.
- A "soft bounce" is a final failure that is neither clearly the recipient's nor the sender's fault: the message expired in the queue, the mailbox was full, or the reason was unclear. Individual retries are not counted, because the policy does not forward them and FR-017 forbids changing that by default.
- A soft-bounce count restarts after a delivery or after 30 days without a failure. A threshold of 0 disables it.
- Existing suppressions with a sender-side cause are not removed automatically. They show their reason, so the operator can review them.
- The Bounce Rules page is not used by processing today. That stays so here; connecting it belongs to spec 018.
- Mailbox, certificate and retention workers are started by spec 010. They get status and recovery from this spec.
- Alert delivery is out of scope (spec 015).
