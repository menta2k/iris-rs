# Feature Specification: Provider analytics

**Feature Branch**: `013-provider-analytics`
**Created**: 2026-12-27
**Status**: Draft
**Input**: Roadmap brief 013: "Delivery, deferral, bounce and complaint rates by mailbox provider and source IP. Uses 012's events and TimescaleDB aggregates. Extends the Dashboard."

## User Scenarios & Testing

### User Story 1 - Compare mailbox providers (Priority: P1)

The operator sees how Gmail, Outlook, Yahoo and others treat the mail: rates of delivery, bounces, deferrals and complaints for a chosen period.

**Why this priority**: Problems almost always start at one provider and are hidden in the total.

**Independent Test**: Record known numbers for two providers; the page shows the exact rates.

**Acceptance Scenarios**:

1. **Given** 90 deliveries and 10 bounces at Google, **When** the period is shown, **Then** Google has a delivery rate of 90%.
2. **Given** a company domain whose mail is hosted by Google, **When** mail is delivered to it, **Then** it counts as Google.
3. **Given** message details are off, **When** the page is shown, **Then** the deferral rate says "not recorded", not 0%.
4. **Given** fewer than 100 messages, **When** a rate is shown, **Then** it is marked as based on few messages.

---

### User Story 2 - Find the sending IP behind it (Priority: P2)

The operator opens a provider and sees the same rates per sending IP and the course over time, and the most frequent reasons.

**Why this priority**: Turns "Outlook is bad" into "Outlook refuses vmta-3 since Tuesday".

**Independent Test**: Give one source many bounces at one provider; it stands out there and nowhere else.

**Acceptance Scenarios**:

1. **Given** two sources, **When** a provider is selected, **Then** each source has its own rates there.
2. **Given** bounces, **When** a provider is selected, **Then** the most frequent answers are listed with their number.
3. **Given** a day with a problem, **When** the course is shown, **Then** that day stands out.

---

### User Story 3 - Correct and fast dashboard (Priority: P2)

The dashboard shows the top providers, and its numbers are right and quick with much data.

**Why this priority**: The bounce total on the dashboard is always 0 today, because it counts a table that nothing fills; and each visit reads all mail ever recorded.

**Independent Test**: Record one bounce; the dashboard shows 1.

**Acceptance Scenarios**:

1. **Given** recorded bounces, **When** the dashboard opens, **Then** the total is their number.
2. **Given** 10 million messages, **When** the dashboard opens, **Then** it loads in under 2 seconds.

### Edge Cases

- Old raw data was deleted by retention: statistics of that time remain.
- Events that arrive hours late still count in the hour they happened.
- Mail recorded before this feature has a provider only if its domain is known.
- Mail to own inbound routes is not sent to a provider and does not count.

## Requirements

### Functional Requirements

- **FR-001**: Each delivery event MUST be assigned to a provider, from the receiving server's name first and the recipient's domain second; unknown ones are "Other".
- **FR-002**: Iris MUST show per provider and per source: messages, delivery rate, bounce rate, deferral rate, complaint rate.
- **FR-003**: Delivery rate is delivered / (delivered + bounced + expired). Bounce rate uses the same base. Deferral rate is failed attempts / all attempts. Complaint rate is complaints / delivered.
- **FR-004**: A rate that cannot be known MUST be shown as such, never as 0.
- **FR-005**: Periods of 24 hours, 7, 30 and 90 days MUST be offered.
- **FR-006**: Statistics MUST be kept longer than raw events, for 400 days.
- **FR-007**: New events MUST be visible within 2 minutes.
- **FR-008**: Dashboard totals MUST be correct; its queries MUST NOT read all raw data.

### Key Entities

- **Provider**: a company that runs mailboxes for many domains.
- **Hourly statistic**: number of events per hour, provider, source and kind.

## Success Criteria

- **SC-001**: Rates equal those computed by hand from the raw events for a test set.
- **SC-002**: 90 days with 10 million messages load in under 2 seconds.
- **SC-003**: At least 95% of mail to the ten largest providers is assigned correctly in the test list.

## Assumptions

- The list of providers is part of Iris and is updated with releases.
- Complaints are assigned to a source only if they name the message (012).
