# Feature Specification: LMTP delivery for inbound routes

**Feature Branch**: `042-lmtp-inbound-delivery`
**Created**: 2026-12-31
**Status**: Implemented, with the deviations listed under "As built"
**Input**: User description: "Add a new delivery method in inbound route via LMTP. The use case is when a mail has to be delivered to a Dovecot server."

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Deliver a domain's mail into Dovecot mailboxes (Priority: P1)

An operator hosts mailboxes on a Dovecot server. In Inbound → Routes they add a route for a domain (or one address), choose the delivery method "LMTP" and enter where the mailbox server listens. After Apply config, mail that arrives for that domain is handed to the mailbox server and appears in the recipient's mailbox.

**Why this priority**: This is the whole use case. Today the only ways to reach a mailbox server are forwarding over SMTP, which a mailbox server often does not accept, or a local mail folder on the Iris node.

**Independent Test**: Create an LMTP route for a test domain pointing at a test mailbox server, apply, send a message to an existing mailbox, and find it in that mailbox.

**Acceptance Scenarios**:

1. **Given** an LMTP route for `example.test` with a reachable mailbox server, **When** a message arrives for `anna@example.test`, **Then** it is delivered to the mailbox server and Mail Logs shows it as delivered with the server's answer.
2. **Given** the route form, **When** the operator chooses "LMTP", **Then** the form asks for the server's host and port, and explains in one line what to enter.
3. **Given** an LMTP route matched by address and another by domain, **When** a message arrives for that address, **Then** the address route wins, as for the other delivery methods.
4. **Given** an LMTP route that is disabled, **When** a message arrives for its domain, **Then** it is handled as if the route did not exist.

---

### User Story 2 - Each recipient gets its own result (Priority: P1)

One message is addressed to several mailboxes of the domain. The mailbox server accepts some and refuses or defers others. Each recipient ends with its own result: delivered, bounced, or tried again later, and none is lost or delivered twice.

**Why this priority**: LMTP answers per recipient. Treating the answers as one would either bounce delivered mail or redeliver it.

**Independent Test**: Send one message to an existing mailbox, a mailbox that does not exist and a mailbox that is over quota; check three separate results.

**Acceptance Scenarios**:

1. **Given** a message for an existing and a non-existing mailbox, **When** it is delivered, **Then** the first is delivered once and the second is refused with the mailbox server's answer, and the sender gets a bounce only for the second.
2. **Given** a mailbox that is temporarily unavailable (for example over quota with a temporary answer), **When** delivery is tried, **Then** only that recipient is tried again later, by the usual retry rules and maximum retry time.
3. **Given** the mailbox server is unreachable, **When** mail arrives, **Then** it waits and is retried; nothing is bounced until the maximum retry time is reached.

---

### User Story 3 - See what happened (Priority: P2)

An operator who is asked "where is my mail" finds the message in Mail Logs or Message Search and sees that it went to the mailbox server, each attempt, and the answer of the server.

**Why this priority**: Without it a failed mailbox delivery cannot be explained, but mail still flows.

**Independent Test**: After the tests of stories 1 and 2, find each message in Message Search and read its attempts and results.

**Acceptance Scenarios**:

1. **Given** a delivered, a refused and a deferred LMTP delivery, **When** the operator opens each in Message Search, **Then** the attempts, the answer text and code, and the result are shown as for other deliveries.
2. **Given** a refused mailbox delivery, **When** the suppression rules are applied, **Then** a mailbox on the operator's own server is not added to the suppression list for outbound mail.

---

### User Story 4 - Check the mailbox server before relying on it (Priority: P3)

Before applying, the operator can test from the route whether the mailbox server answers at the given place, and Self Test reports an LMTP route whose server does not answer.

**Why this priority**: Helpful, but a wrong address also shows up at the first message.

**Independent Test**: Enter a wrong port, run the test, and read a clear message; correct it and see the test pass.

**Acceptance Scenarios**:

1. **Given** an LMTP route, **When** the operator presses "Test connection", **Then** they see whether the server answered as an LMTP server, or the reason it did not, within 10 seconds.
2. **Given** an enabled LMTP route whose server does not answer, **When** Self Test runs, **Then** it reports that route by its domain.

---

### Edge Cases

- The mailbox server expects the full address, or only the part before `@`, as the mailbox name: the route has a choice, full address by default.
- A message for a route's domain arrives with a spam verdict: the route's existing spam setting (off, tag, enforce) applies before delivery, as for the other methods.
- An authenticated submission, or mail from Iris itself, addressed to the route's domain is delivered to the mailbox server too, not sent out to the internet.
- A cluster: every node delivers to the same mailbox server; the server must be reachable from every node.
- The mailbox server answers slowly: delivery waits up to a limit and then counts as a temporary failure.
- The entered host is not valid, or the port is out of range: the form refuses it with the reason.
- An existing route is changed from another method to LMTP: mail already waiting keeps the method it was accepted with.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: An inbound route MUST offer "LMTP" as a delivery method, beside the existing ones, in the UI and the API.
- **FR-002**: For an LMTP route the operator MUST give the mailbox server's host (name or IP address) and port; both are validated when saved.
- **FR-003**: Delivery to a local socket is not offered; the mailbox server is always reached by host and port.
- **FR-004**: Mail matched by an enabled LMTP route MUST be delivered to that mailbox server with the LMTP protocol, after Apply config, on every node.
- **FR-005**: The result MUST be kept per recipient: an accepted recipient is delivered once; a permanently refused one bounces; a temporarily refused one is retried alone.
- **FR-006**: Retries and expiry MUST follow the same rules and the same maximum retry time as other deliveries.
- **FR-007**: The route MUST let the operator choose whether the mailbox is named by the full address (default) or by the part before `@`.
- **FR-008**: Route matching (address before domain), the enabled switch and the spam setting MUST work for LMTP routes as for the existing methods.
- **FR-009**: LMTP deliveries MUST appear in Mail Logs, Message Search and the message investigation with attempts, answer and result, and count as internal mail in the provider statistics.
- **FR-010**: A refused or failing delivery to the operator's own mailbox server MUST NOT add the recipient to the suppression list.
- **FR-011**: The operator MUST be able to test the connection to the mailbox server from the route, and Self Test MUST report an enabled LMTP route whose server does not answer.
- **FR-012**: Creating, changing and deleting an LMTP route MUST need the same permission as other inbound routes and MUST be written to the audit log and Config History.
- **FR-013**: With no LMTP route, the generated configuration MUST be the same as before this feature.
- **FR-014**: The connection to the mailbox server is made without a login and without encryption, on a network the operator trusts; the form says so.

### Key Entities

- **Inbound route**: gains the delivery method "LMTP", with the mailbox server's host and port and the choice of how the mailbox is named. Its domain or address, spam setting and enabled switch are unchanged.
- **Mailbox server**: an LMTP server outside Iris (Dovecot in the use case) that stores mail in mailboxes and answers per recipient. Iris does not manage it or its mailboxes.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: An operator sets up delivery of a domain into an existing mailbox server in under 3 minutes, using only the UI.
- **SC-002**: A message to an existing mailbox is in that mailbox within 5 seconds of being accepted, when the mailbox server is reachable.
- **SC-003**: Of a message to three recipients with three different answers, each recipient has exactly its own result, in 100% of test runs; no recipient is delivered twice.
- **SC-004**: While the mailbox server is down for 30 minutes, no message is lost or bounced, and all are delivered after it returns.
- **SC-005**: For any LMTP delivery the operator finds the answer of the mailbox server in Message Search in under 1 minute.
- **SC-006**: Installations without an LMTP route see no change in their generated configuration or behaviour.

## As built

- **FR-007 (mailbox named by the part before `@`)**: not built. KumoMTA refuses a recipient without a domain. The guide gives the Dovecot setting that does the same (`auth_username_format = %n`).
- **FR-011 (Self Test)**: the check runs on the node that runs Self Test, not on every node.
- **KumoMTA version**: Iris does not know the version of KumoMTA, so Apply does not refuse an old one; the requirement is in the guide and release notes.
- **Retries (FR-006)**: the maximum retry time is the installation's; the first retry is after one minute (as for webhook routes), because the server is the operator's own.
- **FR-009, FR-010** apply to every inbound route, not only LMTP: route mail is "Own routes" and never suppresses.
- **Permission**: `webhook:read` / `webhook:write`, the permission inbound routes already use.
- **No migration**: the kind of a route is not constrained in the database.
- **Traffic shaping**: covered by a policy test; not tried against a live KumoMTA.

## Assumptions

- KumoMTA, version 2025.01.23 or newer, can speak LMTP to a host and port. How it reports per-recipient answers for one message, is to be confirmed in planning against a real KumoMTA and Dovecot.
- The mailbox server and its mailboxes, users, quotas and filters are managed outside Iris. Iris does not check that a mailbox exists before accepting mail.
- One mailbox server per route. Several servers for one domain (load sharing, failover) are out of scope.
- The mailbox server is on a network the operator trusts, and accepts LMTP from the Iris nodes without a login.
- Reading mail (IMAP, POP3) and sending mail from the mailboxes are out of scope.
