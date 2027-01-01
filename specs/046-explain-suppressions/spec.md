# Feature Specification: Bounce classification and suppression decisions

**Feature Branch**: `046-explain-suppressions` (proposed)

**Created**: 2027-01-01

**Status**: Draft for review

**Input**: Critical findings from the Iris operator workflow review. A deliverability operator can explain a refusal and inspect the address decision without repeating a test.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Explain a refusal once (Priority: P1)

Group Bounces, Suppressed addresses, Classification rules, Suppression policy and DSN reports. Provide one SMTP reply tester accessible from a bounce, rule or cause and prefill only the selected reply.

**Why this priority** — Every suppression investigation begins with the refusal.

**Independent Test**: Try mailbox full, invalid mailbox and blocked sender examples from all three entry points. Compare outcomes under the same settings, then check counts and audit history.

**Acceptance Scenarios**

1. **Given** the same reply and settings, **when** the operator tests from a bounce, rule and cause, **then** all three show one consistent decision.
2. **Given** a sender-related refusal, **when** the operator runs the tester, **then** the response explains recipient protection and leaves counters untouched.

### User Story 2 - Review a recipient decision (Priority: P2)

Link the address to its recorded suppression and decision history. Separate the original evidence from a current simulation, including unknown and expired evidence.

**Why this priority** — Historical decisions must remain distinguishable from draft predictions.

**Independent Test**: Change a test rule, preview two known responses and cancel. Check historical decisions and an affected recipient. Verify a read-only user cannot change policy.

**Acceptance Scenarios**

1. **Given** a rule draft affecting one of two sample replies, **when** the operator previews and cancels, **then** the comparison reports one change and neither historical record changes.
2. **Given** a user who cannot read mail, **when** they request historical preview, **then** no sample or count is disclosed.

### Edge Cases

An absent threshold, incomplete address history or unavailable cause is shown explicitly. Sender or infrastructure faults must retain existing recipient protection. Test input stays out of URLs and logs.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001** Group Bounces, Suppressed addresses, Classification rules, Suppression policy and DSN reports. Provide one SMTP reply tester accessible from a bounce, rule or cause and prefill only the selected reply.
- **FR-002** Explain the matching custom or built-in rule, cause, threshold, duration, count or action and reason. Distinguish watch, current cause policy and legacy fallback. A test must leave stored evidence and counters unchanged.
- **FR-003** Link the address to its recorded suppression and decision history. Separate the original evidence from a current simulation, including unknown and expired evidence.
- **FR-004** Preserve rule order, cause editing, lookup, import, export and confirmed removal. Show an unsaved rule preview against a bounded sample of recorded responses with changed and unchanged counts. Apply nothing until saved.
- **FR-005** An absent threshold, incomplete address history or unavailable cause is shown explicitly. Sender or infrastructure faults must retain existing recipient protection. Test input stays out of URLs and logs.

- **FR-006** Preserve existing authorized workflows and deny unauthorized access, including direct entry. Keep secrets out of results, shared links and logs. Record privileged changes with actor and outcome.

### Key Entities

- **Reply** — One of suppress, count or none with policy, watch or as_before provenance. Missing evidence is unknown.
- **Preview** — At most 100 authorized responses from the selected interval, newest first with stable ID tie-break. Exclude message bodies and report the sampled denominator.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001** All nine runs agree by input and create zero suppressions, delivery attempts or counter changes.
- **SC-002** The two-response fixture shows one changed classification and one unchanged result, with zero changes on cancel.
- **SC-003** In the negative cases listed above, no unauthorized data is returned and no unintended change occurs. A reviewer can identify why the action was unavailable without consulting server logs.

## Assumptions

Use 043 navigation and 037 suppression causes. Priorities order delivery within this Critical package. Existing behavior remains the baseline outside these scenarios. No new delivery decisions are introduced.

Implementation must start with failing automated checks at unit, integration and contract or browser level.
