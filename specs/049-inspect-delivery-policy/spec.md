# Feature Specification: Effective delivery policy lookup

**Feature Branch**: `049-inspect-delivery-policy` (proposed)

**Created**: 2027-01-01

**Status**: Draft for review

**Input**: Critical findings from the Iris operator workflow review. An operator can explain how a destination would be handled before sending a message or applying a change.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Explain one destination (Priority: P1)

Accept a destination and optional source, node, sender, listener and message conditions. Show the matched rule or fallback, possible VMTAs, shares, TLS, shaping and relevant limits.

**Why this priority** — A comparison requires a reproducible decision for one input.

**Independent Test**: Simulate default routing, a header condition with and without the header and a weighted group. Check possible sources and excluded choices.

**Acceptance Scenarios**

1. **Given** a weighted route, **when** the operator tries an eligible destination, **then** the result explains all possible sources and their shares.
2. **Given** an omitted decisive header, **when** the operator requests a route explanation, **then** the missing input is flagged and no route is guaranteed.

### User Story 2 - Compare policy revisions (Priority: P2)

Compare active and pending results using the same inputs and node. Support a retained historical version and show which facts still describe current runtime state.

**Why this priority** — Reviewers need to identify the effect of pending changes.

**Independent Test**: Compare two revisions with a TLS change and one unchanged route, then try a removed revision and a limited operator.

**Acceptance Scenarios**

1. **Given** identical inputs and one changed TLS setting, **when** the operator compares active and pending results, **then** the TLS difference is isolated from live facts.
2. **Given** a pruned version, **when** the operator requests that revision, **then** the view explains its absence without substituting the current version.

### Edge Cases

A stored blueprint name alone cannot establish that it was applied. A deleted version or unobserved automation rate stays unavailable. Do not mix simulated and historical facts.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001** Accept a destination and optional source, node, sender, listener and message conditions. Show the matched rule or fallback, possible VMTAs, shares, TLS, shaping and relevant limits.
- **FR-002** When a decision depends on missing data, request that context or show uncertainty. Distinguish a possible source from a guaranteed one. A source filter must never force an impossible route.
- **FR-003** Compare active and pending results using the same inputs and node. Support a retained historical version and show which facts still describe current runtime state.
- **FR-004** Show changed decisions, rule and version links, unsupported behavior and provenance. Respect permissions for history, suppression and inbound details and retain saved test functionality.
- **FR-005** A stored blueprint name alone cannot establish that it was applied. A deleted version or unobserved automation rate stays unavailable. Do not mix simulated and historical facts.

- **FR-006** Preserve existing authorized workflows and deny unauthorized access, including direct entry. Keep secrets out of results, shared links and logs. Record privileged changes with actor and outcome.

### Key Entities

- **Lookup** — One validated simulated envelope and target node per comparison. Incomplete inputs cannot imply a definitive match. Keep headers session-local.
- **Comparison** — Active, pending or retained numeric version. Bind to a revision and node, label current-only runtime facts and suppress inaccessible details.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001** All four cases agree with existing simulation fixtures and create zero outbound messages or configuration changes.
- **SC-002** The one known change is identified without extra changes and no restricted data appears in either result.
- **SC-003** In the negative cases listed above, no unauthorized data is returned and no unintended change occurs. A reviewer can identify why the action was unavailable without consulting server logs.

## Assumptions

Use 043 navigation and 019 simulation. Enrich results with 048 only when available. Priorities order delivery within this Critical package. Existing behavior remains the baseline outside these scenarios. No new delivery decisions are introduced.

Implementation must start with failing automated checks at unit, integration and contract or browser level.
