# Feature Specification: Sending domain management

**Feature Branch**: `045-manage-sending-domains` (proposed)

**Created**: 2027-01-01

**Status**: Draft for review

**Input**: Critical findings from the Iris operator workflow review. A domain administrator can start setup once and maintain signing, DNS, routing and reports for that domain.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Find and resume a domain (Priority: P1)

Combine setup records, DKIM entries and monitored domains into one searchable list. Include unfinished, existing and key-only domains. Show setup progress separately from health and activation.

**Why this priority** — A missing inventory entry risks a second setup.

**Independent Test**: Open a mixed inventory, enter an existing domain with a case variation, resume setup and reload. Confirm the same progress, keys and activation state.

**Acceptance Scenarios**

1. **Given** a partial setup with two selectors, **when** the operator enters the same domain in a different case, **then** the existing setup resumes with both keys intact.
2. **Given** a legacy signing domain without setup, **when** the inventory loads, **then** the domain is visible without implied activation.

### User Story 2 - Maintain a selected domain (Priority: P2)

Keep the selected domain across health, DNS, DKIM rotation and history, routing, DMARC reports and setup. Show last check, selector and pending changes.

**Why this priority** — Ongoing signing and DNS maintenance continues after activation.

**Independent Test**: Select one of two domains, inspect its selector, route and report, rotate a test key through existing safeguards and run a check on an unregistered domain.

**Acceptance Scenarios**

1. **Given** two domains with distinct reports, **when** the operator switches domains during a slow lookup, **then** only the final selection can update the view.
2. **Given** an unregistered name, **when** an operator checks DNS, **then** the result is labeled as a manual check and no domain is created.

### Edge Cases

Report data may be unavailable to a DKIM operator. A reports-only user retains the all-domain report list. Partial loading must show an unavailable source instead of suggesting a missing key.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001** Combine setup records, DKIM entries and monitored domains into one searchable list. Include unfinished, existing and key-only domains. Show setup progress separately from health and activation.
- **FR-002** Make Add domain start or resume the existing twelve-step wizard. Preserve manual DKIM creation, all setup checks, abandon and explicit activation.
- **FR-003** Keep the selected domain across health, DNS, DKIM rotation and history, routing, DMARC reports and setup. Show last check, selector and pending changes.
- **FR-004** Retain manual DNS checks for arbitrary domains without registration. Distinguish a live check from periodic evidence, enforce separate report and routing permissions, and direct global return address edits to global settings.
- **FR-005** Report data may be unavailable to a DKIM operator. A reports-only user retains the all-domain report list. Partial loading must show an unavailable source instead of suggesting a missing key.

- **FR-006** Preserve existing authorized workflows and deny unauthorized access, including direct entry. Keep secrets out of results, shared links and logs. Record privileged changes with actor and outcome.

### Key Entities

- **Domain** — Normalize with existing domain validation, preserve display spelling and group multiple selectors. Match full domain names only.
- **DomainSection** — Domain plus optional selector and authorized section. A global DNS check or report list may omit the domain. Drop late responses after selection changes.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001** Each distinct domain appears exactly once and resuming setup creates zero extra keys or routes.
- **SC-002** All six sections retain the same domain and an ad hoc check creates zero domain records.
- **SC-003** In the negative cases listed above, no unauthorized data is returned and no unintended change occurs. A reviewer can identify why the action was unavailable without consulting server logs.

## Assumptions

Use 043 navigation and 038 domain setup. Priorities order delivery within this Critical package. Existing behavior remains the baseline outside these scenarios. No new delivery decisions are introduced.

Implementation must start with failing automated checks at unit, integration and contract or browser level.
