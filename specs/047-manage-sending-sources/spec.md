# Feature Specification: VMTA and sending IP management

**Feature Branch**: `047-manage-sending-sources` (proposed)

**Created**: 2027-01-01

**Status**: Draft for review

**Input**: Critical findings from the Iris operator workflow review. An operator can inspect a sending identity and manage its warm-up without looking up the address again.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Identify the correct source (Priority: P1)

Provide VMTAs, Groups, IP health and Warm-up tabs. Show group memberships, addresses, health, configuration, warm-up progress, provider statistics and links to matching activity.

**Why this priority** — An address can identify several independent sending identities.

**Independent Test**: Create two identities sharing an address, a disabled identity and an orphan schedule. Select each and compare its groups and dependent routes before cancelling a disable.

**Acceptance Scenarios**

1. **Given** two VMTAs sharing one address, **when** the operator selects one identity, **then** only its own memberships and activity appear.
2. **Given** a schedule without a source, **when** the overview loads, **then** it remains visible without an inferred VMTA.

### User Story 2 - Manage one schedule (Priority: P2)

Open schedule details and history from the selected VMTA or IP. Reuse edit, start, pause, resume, delete, plan proposal and protection settings with existing confirmations.

**Why this priority** — Schedule changes can affect traffic on a different node.

**Independent Test**: Pause and resume an eligible test schedule, inspect its history from both entry points and try the same action as a viewer.

**Acceptance Scenarios**

1. **Given** an active schedule, **when** the operator pauses it from IP detail, **then** history and the schedule list show the same pause reason.
2. **Given** a reassigned schedule, **when** the operator submits a stale action, **then** the mutation is blocked and the selection is refreshed.

### Edge Cases

A removed source, null assignment or changed schedule blocks stale actions. A VMTA name or shared IP alone cannot authorize an edit.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001** Provide VMTAs, Groups, IP health and Warm-up tabs. Show group memberships, addresses, health, configuration, warm-up progress, provider statistics and links to matching activity.
- **FR-002** Preserve disabled sources, multiple identities sharing an IP and legacy schedules without a VMTA. Show known rule and group dependencies before disabling, with an explicit incomplete indicator if any are hidden.
- **FR-003** Open schedule details and history from the selected VMTA or IP. Reuse edit, start, pause, resume, delete, plan proposal and protection settings with existing confirmations.
- **FR-004** Explain applied, waiting for configuration, disabled, shaping-controlled and paused states. Refresh both list and detail after a change and keep the original selection.
- **FR-005** A removed source, null assignment or changed schedule blocks stale actions. A VMTA name or shared IP alone cannot authorize an edit.

- **FR-006** Preserve existing authorized workflows and deny unauthorized access, including direct entry. Keep secrets out of results, shared links and logs. Record privileged changes with actor and outcome.

### Key Entities

- **Source** — Stable identity for navigation and edits. Unassigned legacy rows remain visible but have no inferred source.
- **Schedule** — Draft, active, paused or completed keyed by schedule ID. Treat applied and waits_for as independent facts.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001** All four fixture entries remain reachable and zero actions target the other identity.
- **SC-002** The relevant schedule opens in one action and both views agree after each successful change.
- **SC-003** In the negative cases listed above, no unauthorized data is returned and no unintended change occurs. A reviewer can identify why the action was unavailable without consulting server logs.

## Assumptions

Use 043 navigation, 016 warm-up and 028 shared limits. Priorities order delivery within this Critical package. Existing behavior remains the baseline outside these scenarios. No new delivery decisions are introduced.

Implementation must start with failing automated checks at unit, integration and contract or browser level.
