# Feature Specification: IP reputation and adaptive warm-up

**Feature Branch**: `016-ip-reputation-warmup`
**Created**: 2026-12-27
**Status**: Draft
**Input**: Roadmap brief 016: "One page per sending IP; pause warm-up on bad signals. Extends existing schedules with pause and resume. Needs 013."

## User Scenarios & Testing

### User Story 1 - Warm-up that limits mail (Priority: P1)

The operator plans the warm-up of a new sending IP. Each day it sends at most the planned number; the rest goes through the other IPs of its group.

**Why this priority**: Schedules can be saved, paused and resumed today, but they have no effect on mail at all.

**Independent Test**: A group with a new and an old IP, 3 a day for the new one: of 12 messages 3 go through the new one and 9 through the old.

**Acceptance Scenarios**:

1. **Given** an active schedule, **When** the day's number is reached, **Then** further mail uses other IPs of the group.
2. **Given** the next day, **When** the schedule moves on, **Then** the new limit applies without Apply config.
3. **Given** a group with only this IP, **When** the limit is reached, **Then** the mail waits, and the page warned about this when the schedule was made.
4. **Given** a cluster, **When** all nodes send through this IP, **Then** together they stay within the limit.
5. **Given** the last step is done, **When** the schedule completes, **Then** the limit is gone.
6. **Given** no schedule, **When** the policy is generated, **Then** it is byte-identical to before.

---

### User Story 2 - One page per sending IP (Priority: P1)

The operator opens a sending IP and sees its rates per provider, whether it is on a blocklist, its DNS and its warm-up.

**Independent Test**: With known data, the page shows the same numbers as Provider Analytics, and a listed test address is shown as listed.

**Acceptance Scenarios**:

1. **Given** a sending IP, **When** its page is opened, **Then** its state is one of good, watch, bad or unknown, with the reasons.
2. **Given** a blocklist lists the IP, **When** the next check ran, **Then** this is shown with the time since when.
3. **Given** too few messages, **When** the page is opened, **Then** the state is unknown, not good.

---

### User Story 3 - Slow down on bad signals (Priority: P2)

When providers refuse mail from a warming IP, its warm-up pauses by itself and says why.

**Independent Test**: Raise the bounce rate of a warming IP over the limit: the schedule pauses and the limit goes back one step.

**Acceptance Scenarios**:

1. **Given** a bad signal, **When** the next check runs, **Then** the schedule pauses, goes back one step, and an incident is recorded.
2. **Given** a paused schedule, **When** the operator resumes it, **Then** it continues from this step.
3. **Given** a schedule set to resume by itself, **When** signals were good for 48 hours, **Then** it does.

### Edge Cases

- Redis is not available: the last known limit stays.
- The IP is used by several nodes through a proxy.
- A schedule from an old version without a usable plan is shown as "needs a plan" and has no effect.
- Traffic shaping automation is on: it decides limits itself, so schedules cannot be used together with it.

## Requirements

### Functional Requirements

- **FR-001**: An active schedule MUST limit the number of messages per day sent through its IP, over all nodes.
- **FR-002**: The limit MUST change by day, pause and resume without Apply config, within 5 minutes.
- **FR-003**: A schedule MUST have a plan of daily numbers; a proposed plan is offered.
- **FR-004**: Iris MUST check all sending IPs against the configured blocklists at least every 6 hours and keep the results.
- **FR-005**: Each sending IP MUST have a page with rates per provider, blocklists, reverse DNS, warm-up and history.
- **FR-006**: A schedule MUST pause when the IP is listed, or its bounce rate, deferral rate or complaint rate over 24 hours is above the limit with at least 100 messages.
- **FR-007**: Every change of a schedule, by a person or by Iris, MUST be recorded.
- **FR-008**: Existing schedules MUST NOT start to limit mail by an upgrade alone; the operator has to give them a plan and start them.
- **FR-009**: Without an active schedule the policy MUST be byte-identical to before.

### Key Entities

- **Warm-up schedule** (IP, plan, step, state, reason), **IP health** (lists, DNS, state, since).

## Success Criteria

- **SC-001**: A warming IP never sends more than 105% of the day's number.
- **SC-002**: A bad signal pauses the warm-up within 15 minutes.
- **SC-003**: A listing is visible within 6 hours.

## Assumptions

- A day of a schedule is 24 hours from its start.
- "Sent through" counts attempts, because receivers count these.
