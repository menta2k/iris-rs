# Feature Specification: Policy simulator

**Feature Branch**: `019-policy-simulator`
**Created**: 2026-12-27
**Status**: Draft
**Input**: Roadmap brief 019: "Explain what would happen to a message. Should run the generated policy itself rather than copy its logic, so the two cannot disagree."

## User Scenarios & Testing

### User Story 1 - What would happen to this message? (Priority: P1)

The operator enters sender, recipient, headers and where the message comes from. Iris shows step by step what the active policy does: accepted or refused, route, group, possible sending IPs, signature, encryption.

**Why this priority**: With routing rules, inbound routes and suppressions together, nobody can predict the result by reading.

**Independent Test**: For a set of messages, the simulator and a real kumod with the same policy give the same decision and queue.

**Acceptance Scenarios**:

1. **Given** a routing rule by header, **When** a message with that header is simulated, **Then** the group and its sending IPs with their shares are shown.
2. **Given** a suppressed recipient, **When** it is simulated, **Then** the result is the refusal with its text.
3. **Given** a listener that allows only certain sender domains, **When** another one is used with a login, **Then** the result is the refusal.
4. **Given** an inbound route, **When** its recipient is used, **Then** the route and destination are shown.
5. **Given** any simulation, **When** it runs, **Then** no mail is sent and nothing is written.

---

### User Story 2 - Try a change before applying it (Priority: P1)

The operator runs the same message against the active and the saved but not applied configuration and sees the difference.

**Independent Test**: Change a rule without applying: the two results differ in the group only.

**Acceptance Scenarios**:

1. **Given** unapplied changes, **When** a message is simulated, **Then** both results are shown with differences marked.
2. **Given** a cluster, **When** a node is chosen, **Then** the policy of this node is used.

---

### User Story 3 - Keep test messages (Priority: P3)

The operator saves messages with the expected result. Before Apply, Iris runs all and warns about unexpected results.

**Independent Test**: Save an expectation, change the rule: Apply warns.

**Acceptance Scenarios**:

1. **Given** saved tests, **When** the preview is opened, **Then** it says how many pass and lists the others.
2. **Given** a failing test, **When** Apply is pressed, **Then** the operator has to confirm.

### Edge Cases

- The policy calls something the simulator does not know: the result says so instead of guessing.
- An endless loop or huge memory use in the policy is stopped.
- Spam scan: the operator chooses the assumed result; the scanner is not called.
- Shaping automation is not simulated, and this is said.

## Requirements

### Functional Requirements

- **FR-001**: The simulator MUST run the generated policy itself.
- **FR-002**: It MUST NOT send mail, write to Redis, or reach the network, except to read whether the recipient is suppressed.
- **FR-003**: The result MUST show: decision and text, route, queue, group, sources with shares, signatures, encryption, limits, and changes to sender and headers.
- **FR-004**: Unknown functions MUST be reported by name.
- **FR-005**: A run MUST end within 2 seconds and use at most 64 MB.
- **FR-006**: The active, the unapplied and any earlier version MUST be selectable, and the node in a cluster.
- **FR-007**: Secrets MUST NOT be needed, and not appear in the result.
- **FR-008**: Saved tests MUST be run with the preview.

### Key Entities

- **Simulated message**, **result** with steps, **saved test** (message, expected decision, group).

## Success Criteria

- **SC-001**: Decision and queue equal those of a real kumod for 100% of at least 20 test messages.
- **SC-002**: A result is shown in under 2 seconds.
- **SC-003**: An operator finds out why a message takes a route without reading the policy.

## Assumptions

- DNS is not asked, so the receiving server is not shown.
- Limits are shown, not counted.
