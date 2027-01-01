# Feature Specification: Unified message search and investigation

**Feature Branch**: `044-unify-messages` (proposed)

**Created**: 2027-01-01

**Status**: Draft for review

**Input**: Critical findings from the Iris operator workflow review. A support operator can follow a delivery event to one investigation and return to the original search.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Find messages or watch events (Priority: P1)

Provide Search and Live events in Messages. Keep individual attempts separate from grouped messages. Preserve paging, saved filters, exports, pause, unseen count and reconnect behavior.

**Why this priority** — Delivery support starts with finding the correct message.

**Independent Test**: Search for a recipient with three attempts. Switch to Live events, pause during two arrivals, resume and return to Search. Verify the grouped row, event rows and original filters.

**Acceptance Scenarios**

1. **Given** two deferrals and a delivery for one ID, **when** the operator switches views, **then** Search groups one message and Live events lists three events.
2. **Given** two arrivals during pause, **when** the operator resumes, **then** the count clears after one refresh and only one subscription remains.

### User Story 2 - Investigate from either list (Priority: P2)

Expose a direct Investigate action in both views. Share overview, timeline, submission, routing, authentication, SMTP replies and raw evidence where recorded. Preserve quick inspection and copy actions.

**Why this priority** — A single evidence view prevents conflicting explanations.

**Independent Test**: Open the same fixture from both lists. Compare its timeline and version, then go Back. Repeat with recording disabled and a deleted rule.

**Acceptance Scenarios**

1. **Given** a retained version on a message, **when** the operator chooses Investigate from its event, **then** the recorded version opens directly from the investigation.
2. **Given** an unlinked event, **when** the operator opens the row, **then** raw evidence stays available with an explanation for the missing timeline.

### Edge Cases

An event without a usable message identifier still opens raw details. A missing historical fact stays unknown. Changing tabs during a late response must never replace a newer selection.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001** Provide Search and Live events in Messages. Keep individual attempts separate from grouped messages. Preserve paging, saved filters, exports, pause, unseen count and reconnect behavior.
- **FR-002** Carry recipient and compatible time boundaries between tabs. Retain view-specific filters separately and show any unsupported filter. Keep at most one live subscription.
- **FR-003** Expose a direct Investigate action in both views. Share overview, timeline, submission, routing, authentication, SMTP replies and raw evidence where recorded. Preserve quick inspection and copy actions.
- **FR-004** Link the recorded rule, VMTA, source, queue, suppression and retained configuration version with permission checks. Return to the original results, including the selected row.
- **FR-005** An event without a usable message identifier still opens raw details. A missing historical fact stays unknown. Changing tabs during a late response must never replace a newer selection.

- **FR-006** Preserve existing authorized workflows and deny unauthorized access, including direct entry. Keep secrets out of results, shared links and logs. Record privileged changes with actor and outcome.

### Key Entities

- **MessageView** — Search groups by message identity. Live lists distinct event IDs. Switching suspends the prior stream and restores compatible criteria only.
- **Evidence** — Use the existing investigation identifier when verified. Retain the selected event ID separately and never treat an arbitrary header as the stored identifier.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001** One grouped message remains distinct from three recorded attempts and two paused arrivals are counted once.
- **SC-002** Both entry points reach the same investigation in one action with zero secondary searches.
- **SC-003** In the negative cases listed above, no unauthorized data is returned and no unintended change occurs. A reviewer can identify why the action was unavailable without consulting server logs.

## Assumptions

Use 043 navigation and existing 041 investigations. Priorities order delivery within this Critical package. Existing behavior remains the baseline outside these scenarios. No new delivery decisions are introduced.

Implementation must start with failing automated checks at unit, integration and contract or browser level.
