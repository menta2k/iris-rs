# Feature Specification: Default route

**Feature Branch**: `027-default-route` | **Created**: 2026-12-28 | **Status**: Implemented

**Input**: "there will be a possibility to come mails that don't match any routing rule, so we have to add something like a default route: if nothing is matched use this VMTA or group of VMTAs"

## User Scenarios & Testing

### User Story 1 - Mail without a matching rule uses my addresses (P1)

An operator chooses one VMTA or VMTA group as the default route on the page of the routing rules. All outgoing mail that no rule matches goes through it, on every node, with the address and EHLO domain of the VMTA.

**Why this priority**: without it such mail leaves from the address and with the name of the machine, which receivers trust less.

**Independent Test**: set a default route, apply, send mail that no rule matches; the receiver sees the EHLO domain of the VMTA.

**Acceptance Scenarios**:

1. **Given** a default route, **When** mail matches no rule, **Then** it uses the default route.
2. **Given** a default route, **When** a rule matches, **Then** the target of the rule is used.
3. **Given** no default route, **When** the policy is generated, **Then** it is byte for byte as before.
4. **Given** mail that never passed the rules (HTTP API of KumoMTA) or was queued before Apply, **When** it is sent, **Then** it uses the default route too.

### User Story 2 - The default route cannot break unnoticed (P2)

**Acceptance Scenarios**:

1. **Given** a VMTA or group is the default route, **When** it is renamed, **Then** the default route follows.
2. **Given** the same, **When** someone disables it or takes the last enabled VMTA from the group, **Then** this is refused with the reason.
3. **Given** it became unusable another way (restore, all VMTAs of the group disabled), **Then** the page and the self-test say so, and mail is sent as without a default route instead of waiting.
4. **Given** VMTAs but no default route, **Then** the self-test warns.

### Edge Cases

- Mail that an inbound route forwards to another server keeps its present way: that server is often internal and not reachable from a public address.
- A disabled VMTA in a group is left out. Before, its share left from the address of the machine.
- A node with an earlier version keeps its configuration, and does not ignore the setting.

## Requirements

- **FR-001**: One default route for the cluster: none, one VMTA, or one VMTA group.
- **FR-002**: Reading needs `routing:read`, changing `routing:write`; changes are audited and take effect after Apply config.
- **FR-003**: The message simulator says when the default route was used.
- **FR-004**: A warm-up warns if the default route sends only through the VMTA.

## Success Criteria

- **SC-001**: With a default route, no outgoing mail introduces itself with the name of the machine.
- **SC-002**: Without one, no installation sees a changed policy, except for disabled VMTAs in groups.
