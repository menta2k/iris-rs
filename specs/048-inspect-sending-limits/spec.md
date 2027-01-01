# Feature Specification: Effective sending limits

**Feature Branch**: `048-inspect-sending-limits` (proposed)

**Created**: 2027-01-01

**Status**: Draft for review

**Input**: Critical findings from the Iris operator workflow review. An operator can tell which restrictions apply to a sending source and why a cluster appears slower than configured.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Explain the current restriction (Priority: P1)

Show the selected VMTA and node, configured and applied rates, daily warm-up allowance, burst and connection limits with units, origin and observation time.

**Why this priority** — Operators need a trustworthy baseline before diagnosing a cluster.

**Independent Test**: Inspect a VMTA with a daily allowance, hourly rate and connection cap. Remove counter evidence and check that remaining capacity becomes unknown.

**Acceptance Scenarios**

1. **Given** an hourly rate and connection limit, **when** the operator opens a source, **then** the two restrictions are shown separately with scope and units.
2. **Given** no reliable usage counter, **when** the operator checks remaining allowance, **then** the value is unknown even if delivery counts exist.

### User Story 2 - Explain cluster disagreement (Priority: P2)

Show whether nodes share or divide the daily allowance, which nodes have adopted the change, how many participate and which nodes still need attention.

**Why this priority** — Mixed adoption can explain reduced throughput.

**Independent Test**: Toggle sharing in a two-node fixture. Inspect before apply, after one adopts, after both adopt and during loss of counter access. Confirm no change to mail handling.

**Acceptance Scenarios**

1. **Given** one of two nodes on an older snapshot, **when** the operator checks limits, **then** the view identifies the lagging node and divided allowance.
2. **Given** a shared configuration with unavailable counters, **when** the operator refreshes, **then** the outage is visible without an implied unlimited rate.

### Edge Cases

A stale reading must never imply unlimited capacity. An inactive source, no schedule and exhausted allowance are distinct. Inspection cannot restart a node or consume quota.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001** Show the selected VMTA and node, configured and applied rates, daily warm-up allowance, burst and connection limits with units, origin and observation time.
- **FR-002** Explain the controlling limit among comparable constraints and display independent constraints separately. Label shaping, absent observations and unknown values. Show used and remaining allowance only from trustworthy counters for that window.
- **FR-003** Show whether nodes share or divide the daily allowance, which nodes have adopted the change, how many participate and which nodes still need attention.
- **FR-004** Report maintenance nodes, missing snapshots, unavailable Valkey and partial rollout without claiming the saved setting is active everywhere. Provide a permission-aware link to deployment status.
- **FR-005** A stale reading must never imply unlimited capacity. An inactive source, no schedule and exhausted allowance are distinct. Inspection cannot restart a node or consume quota.

- **FR-006** Preserve existing authorized workflows and deny unauthorized access, including direct entry. Keep secrets out of results, shared links and logs. Record privileged changes with actor and outcome.

### Key Entities

- **Limit** — Value with unit, window, scope, origin and evidence time or explicit unknown reason. Compare only equal dimensions with known semantics.
- **Allocation** — Positive division factor from the existing warm-up calculation. Report sharing only when effective on every participating node. Missing evidence cannot imply convergence.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001** Every displayed limit has a unit, origin and timestamp or explicit unavailable reason. Zero fabricated remaining counts.
- **SC-002** All four stages agree with the existing allocation calculation and identify incomplete evidence.
- **SC-003** In the negative cases listed above, no unauthorized data is returned and no unintended change occurs. A reviewer can identify why the action was unavailable without consulting server logs.

## Assumptions

Integrate with 047 source details and 028 shared limits. Priorities order delivery within this Critical package. Existing behavior remains the baseline outside these scenarios. No new delivery decisions are introduced.

Implementation must start with failing automated checks at unit, integration and contract or browser level.
