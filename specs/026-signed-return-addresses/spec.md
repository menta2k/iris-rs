# Feature Specification: Signed return addresses for the whole cluster

**Feature Branch**: `026-signed-return-addresses`

**Created**: 2026-12-28

**Status**: Draft

**Input**: User description: "Signed return addresses (VERP) as a cluster-wide configuration controlled from the UI: Iris creates and shares the secret itself, one pattern such as `bounce.kumo2.{domain}` is entered in Global settings, and the self-test checks its DNS"

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Turn it on once for all nodes (Priority: P1)

An administrator turns on signed return addresses in Global settings, enters one pattern and applies the configuration. Every node then sends mail with a return address of the sender's own domain, without anybody logging in to a node.

**Why this priority**: Receivers refuse mail whose sender mailbox does not exist. Today this needs a secret, a file and a restart on every node by hand.

**Independent Test**: With two sending domains, turn it on, apply, send a mail from each, and look at the envelope sender.

**Acceptance Scenarios**:

1. **Given** the pattern `bounce.kumo2.{domain}` and a DKIM key for `cars.bg`, **When** a mail from `no-reply@cars.bg` is sent, **Then** its return address is a signed one at `bounce.kumo2.cars.bg`.
2. **Given** the same, **When** the mail is from `news.cars.bg`, which has no key of its own, **Then** `bounce.kumo2.cars.bg` is used, as for DKIM.
3. **Given** the pattern, **When** the From domain has no DKIM key, **Then** the return address stays as it was.
4. **Given** several nodes, **When** the configuration is applied, **Then** all sign with the same secret, and any of them recognises the bounces of the others.
5. **Given** an installation that did not turn it on, **When** Iris is updated, **Then** its generated policy does not change.

---

### User Story 2 - Get the DNS right (Priority: P1)

The administrator sees which DNS records are needed, and the self-test says whether they are there and lead to this system.

**Why this priority**: Without them bounces are lost and some receivers refuse the mail.

**Independent Test**: Turn it on without DNS records and run the self-test; add them and run it again.

**Acceptance Scenarios**:

1. **Given** the pattern is saved, **When** the administrator opens Global settings, **Then** the MX and SPF records for each domain are listed, ready to copy.
2. **Given** a bounce domain without MX record, **When** the self-test runs, **Then** it fails and names the domain.
3. **Given** an MX record that leads to another server, **When** the self-test runs, **Then** it says so.
4. **Given** no listener on port 25, **When** the self-test runs, **Then** it warns that bounces cannot arrive.

---

### User Story 3 - Bounces keep counting (Priority: P2)

Bounces of mail signed before a change are still recognised.

**Independent Test**: Send a bounce for an address signed with the secret from the configuration file after turning the setting on.

**Acceptance Scenarios**:

1. **Given** an installation with the secret in its environment, **When** the setting is turned on, **Then** bounces signed with either secret are recognised.
2. **Given** the setting is turned off again, **When** a late bounce arrives, **Then** its signature is still recognised.

### Edge Cases

- A bounce domain that is also a sending domain or has an inbound route would swallow its mail: refused.
- `{domain}` alone, twice, or inside a word; a result that is not a domain name: refused.
- Turned on without a domain: refused.
- A node with an earlier version of Iris could only sign with an empty secret: it keeps its configuration until it is updated.
- The secret file is missing: the mail is sent with its own return address, and the log says why. It is never signed with an empty secret.
- Bounces themselves (empty sender) keep the empty sender.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: Global settings MUST have a switch for signed return addresses. The bounce domain MUST accept a fixed domain or a pattern with `{domain}`.
- **FR-002**: A pattern MUST be expanded for every enabled DKIM domain. Mail from a subdomain without a key MUST use its nearest parent. Other mail MUST keep its return address.
- **FR-003**: Iris MUST create the secret itself, once for the cluster, store it encrypted and write it on each node to a file that only Iris and KumoMTA can read.
- **FR-004**: The secret MUST NOT appear in the policy, snapshots, versions, the audit log, logs or answers of the API.
- **FR-005**: Every node MUST recognise bounces signed with the secret without a restart of Iris, and also those signed with the one from the environment.
- **FR-006**: The configuration file MUST keep working as before. The generated policy MUST NOT change until the switch is turned on.
- **FR-007**: A node that cannot use the new form MUST refuse it and keep the previous configuration.
- **FR-008**: The needed DNS records MUST be shown, and the self-test MUST check them and the listener.
- **FR-009**: Settings that would swallow regular mail MUST be refused with a reason.

### Key Entities

- **Signing secret**: one per cluster; encrypted.
- **Bounce domain**: fixed or pattern; expanded per sending domain.

## Success Criteria *(mandatory)*

- **SC-001**: Turning it on takes one change in the UI, DNS records and Apply, and no work on any node.
- **SC-002**: 100% of mail from domains with a DKIM key has a return address of the same organisation.
- **SC-003**: 100% of bounces to these addresses are recognised by every node.
- **SC-004**: The generated policy of installations that do not use it is byte for byte the same.

## Assumptions

- The secret is not rotated: it only prevents forged bounces.
- After the pattern is changed, bounces to the previous domain are refused, as today.
- KumoMTA restarts once when it is turned on, because of the logging of the original sender.
- Mail handed directly to the HTTP API of KumoMTA is not covered, as today. Mail through Iris is.
