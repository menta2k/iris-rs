# Feature Specification: Task navigation and contextual links

**Feature Branch**: `043-unify-navigation` (proposed)

**Created**: 2027-01-01

**Status**: Draft for review

**Input**: Critical findings from the Iris operator workflow review. An operator can find a familiar action under a shorter menu and return to the same working set.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Find every existing page (Priority: P1)

Group all 49 full-access menu links under the five sections and 24 destinations in the route inventory. Keep each former name searchable and select its corresponding tab.

**Why this priority** — Navigation errors are the first obstacle in every workflow.

**Independent Test**: Open every old bookmark as an owner, then repeat with restricted roles. Each authorized bookmark opens its original action and denied pages reveal no records.

**Acceptance Scenarios**

1. **Given** an owner with a saved Mail Logs link, **when** they refresh the filtered URL, **then** Messages opens Live events with the same filters and the former label remains searchable.
2. **Given** a user with only report access, **when** they open Sending domains, **then** they see DMARC and no restricted domain requests run.

### User Story 2 - Follow an entity and return (Priority: P2)

Make a displayed recipient, message, sending IP, VMTA, sending domain, provider, rule, version, queue, incident, suppression cause or node open its precise authorized context when identifiable.

**Why this priority** — Returning to the same working set saves repeated searches.

**Independent Test**: Follow a filtered incident to its configuration, cancel a dirty exit, then return. Repeat for each entity type with missing and forbidden targets.

**Acceptance Scenarios**

1. **Given** a paginated incident list, **when** the operator follows a version link and goes Back, **then** the previous filters, position and focus return.
2. **Given** a missing historical identity, **when** the operator inspects its label, **then** the original name remains visible without a misleading current link.

### Edge Cases

A deleted identity, ambiguous historical name or expired version must never open a different current object. A group with zero visible tabs disappears.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001** Group all 49 full-access menu links under the five sections and 24 destinations in the route inventory. Keep each former name searchable and select its corresponding tab.
- **FR-002** Preserve existing paths, query parameters, fragments and nested detail links on refresh. Expose only permitted tabs and avoid loading inaccessible or inactive views.
- **FR-003** Make a displayed recipient, message, sending IP, VMTA, sending domain, provider, rule, version, queue, incident, suppression cause or node open its precise authorized context when identifiable.
- **FR-004** Show breadcrumbs, retain compatible filters, page, order, scroll and focus on Back, and protect unsaved edits. Clear transient context on logout or role loss.
- **FR-005** A deleted identity, ambiguous historical name or expired version must never open a different current object. A group with zero visible tabs disappears.

- **FR-006** Preserve existing authorized workflows and deny unauthorized access, including direct entry. Keep secrets out of results, shared links and logs. Record privileged changes with actor and outcome.

### Key Entities

- **Destination** — Existing read permission or signed-in access per leaf. A parent is visible if any child is allowed. Check write permission separately.
- **ReturnContext** — Known internal route plus validated ID or scoped query, scoped to the current session. Discard external targets and clear state on logout.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001** 49 of 49 links resolve and all 24 destinations are reachable by keyboard at 320 and 1440 pixels.
- **SC-002** All 12 entity cases open the intended record or an explicit unavailable state. No repeated search is necessary.
- **SC-003** In the negative cases listed above, no unauthorized data is returned and no unintended change occurs. A reviewer can identify why the action was unavailable without consulting server logs.

## Assumptions

Start here. Keep existing pages working behind the new navigation until each consolidation ships. See the [complete navigation inventory](contracts/navigation.md). Priorities order delivery within this Critical package. Existing behavior remains the baseline outside these scenarios. No new delivery decisions are introduced.

Implementation must start with failing automated checks at unit, integration and contract or browser level.
