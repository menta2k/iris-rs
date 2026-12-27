# Feature Specification: Alerting and incidents

**Feature Branch**: `015-alerting`
**Created**: 2026-12-27
**Status**: Draft
**Input**: Roadmap brief 015: "Rules, acknowledgement, silencing, recovery and an incident timeline next to configuration versions. Needs 009, 010 and 011."

## User Scenarios & Testing

### User Story 1 - Hear about problems (Priority: P1)

Iris notices problems by itself and notifies the chosen channels once when one starts and once when it is over.

**Why this priority**: Iris can send notifications (010), but nothing triggers one. Problems are found only by looking.

**Independent Test**: Stop a worker: one notification; start it: one about the recovery.

**Acceptance Scenarios**:

1. **Given** a rule with a channel, **When** its condition lasts as long as the rule says, **Then** an incident opens and one notification is sent.
2. **Given** an open incident, **When** the condition continues, **Then** no further notification is sent, except as a reminder if the rule has one.
3. **Given** an open incident, **When** the condition is over, **Then** it closes and one notification says so.
4. **Given** a new installation, **When** the page is opened, **Then** useful rules exist and incidents appear, and the page says that no channel is chosen yet.
5. **Given** a channel that fails, **When** a notification is due, **Then** it is repeated, and the failure is visible.

---

### User Story 2 - Handle an incident (Priority: P2)

An operator acknowledges an incident so that others know, adds a note, or silences a known problem for some time.

**Independent Test**: Acknowledge: reminders stop. Silence a rule: a new incident is recorded but not sent.

**Acceptance Scenarios**:

1. **Given** an open incident, **When** it is acknowledged, **Then** name and time are shown and reminders stop.
2. **Given** a silence for a rule or subject, **When** a problem starts, **Then** it is recorded as silenced and nothing is sent.
3. **Given** a silence ends and the problem continues, **When** the next check runs, **Then** the notification is sent.
4. **Given** a node in maintenance (017), **When** it is unreachable, **Then** nothing is sent.

---

### User Story 3 - What changed before it started? (Priority: P2)

The incident page shows a time line with the configuration versions, deployments and maintenance around the start.

**Independent Test**: Apply a version, then cause an incident: the version is shown right before it.

**Acceptance Scenarios**:

1. **Given** a version applied 10 minutes before an incident, **When** the incident is opened, **Then** the version is on its time line with a link to its changes.

### Edge Cases

- A value that goes up and down around the limit must not send notifications all the time.
- The database is unavailable: no alert can be sent; the traffic check of 017 and outside monitoring are for this.
- The leader changes: nothing is sent twice.
- A rule is deleted while its incident is open: the incident closes.
- Missing data is not "all good" and not a problem of the rule either.

## Requirements

### Functional Requirements

- **FR-001**: Rules MUST exist for: worker stalled; node not seen; configuration not taken by a node; deployment stopped; queue too large; queue too old; bounce, deferral and complaint rate per provider or source; certificate close to expiry; domain failing; sending IP on a blocklist; suppressions rising unusually.
- **FR-002**: Each rule MUST have a severity, a limit where it applies, a duration, channels, an optional reminder, and can be turned off.
- **FR-003**: For each subject (node, queue, domain) of a rule there MUST be at most one open incident.
- **FR-004**: A notification MUST be sent once per start and end; attempts MUST be repeated for up to 1 hour.
- **FR-005**: An incident MUST close only after its condition was over for the rule's duration, at least 2 minutes.
- **FR-006**: Operators MUST be able to acknowledge, comment and silence; all of it audited.
- **FR-007**: Incidents MUST be kept for 400 days with everything that happened to them.
- **FR-008**: Conditions MUST be checked at least every 60 seconds.
- **FR-009**: Notifications MUST NOT contain passwords or full recipient addresses.

### Key Entities

- **Rule**, **incident** (rule, subject, state, value), **incident event** (opened, notified, acknowledged, note, closed), **silence** (rule or subject, end, reason).

## Success Criteria

- **SC-001**: A stopped worker or node is notified within 3 minutes.
- **SC-002**: Ten minutes of a value going up and down around a limit cause at most one start and one end.
- **SC-003**: 0 duplicate notifications when the leader changes.

## Assumptions

- Channels are those of 010.
- Rates with fewer than 100 messages do not alert.
