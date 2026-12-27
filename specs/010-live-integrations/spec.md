# Feature Specification: Live integrations

**Feature Branch**: `010-live-integrations`

**Created**: 2026-12-26

**Status**: Draft

**Input**: Functional review of iris-rs, section 2.4 ("Several production integrations still use stubs"), extended with further placeholders found while verifying it on 2026-12-26.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Iris never reports success for something it did not do (Priority: P1)

An operator or connected system can trust every "accepted", "done" or "not listed" answer. If a function is simulated or not set up, Iris says so.

**Why this priority**: Several functions report success and do nothing. The worst is mail injection: Iris answers "accepted" and discards the message, so the sender believes it was sent.

**Independent Test**: On a live installation, use every function in the table below and confirm the effect is real or the answer is a clear error.

| Function | What happens today |
|---|---|
| Mail injection API | Says accepted, discards the message |
| Service reload and restart (KumoMTA Config page) | Says accepted, does nothing |
| Blocklist check | Always says "not listed", without checking |
| Certificate request | Says active, but the certificate is self-signed and thrown away |
| Mailbox account verify | Result comes from a simulation |
| Inbox probe | Says sent, but no message is sent |
| Test notification | Says queued, sends nothing |
| Run retention now | Says it ran, runs nothing |
| Event processor test | Says tested, contacts nothing |

**Acceptance Scenarios**:

1. **Given** a live mail server, **When** a system injects a message with a valid credential, **Then** it enters the sending pipeline with the usual signing, routing and suppression, and only then is "accepted" returned.
2. **Given** the mail server is unreachable, **When** a message is injected, **Then** the sender gets a temporary error and can retry.
3. **Given** the operator presses Reload or Restart, **When** it completes, **Then** the page shows the real result and which node it applied to.
4. **Given** an IP on a public blocklist, **When** it is checked, **Then** the list is named; if a list cannot be queried the answer is "unknown", not "not listed".
5. **Given** an integration is simulated or disabled, **When** its page is opened, **Then** a label says so and its actions do not claim real results.

---

### User Story 2 - Real inbox placement checks (Priority: P2)

An operator sends a probe to a monitored mailbox and learns whether it reached the inbox or spam.

**Why this priority**: The mailbox connections already exist in the product but are not in use, so this gives a lot of value for little work.

**Independent Test**: Send a probe to a test mailbox and see the correct placement.

**Acceptance Scenarios**:

1. **Given** correct mailbox details, **When** the operator verifies the account, **Then** it succeeds; with a wrong password it fails with a clear reason.
2. **Given** a verified account, **When** a probe is sent, **Then** a real message is delivered and its placement appears within 5 minutes of arrival.
3. **Given** a probe has not arrived after 24 hours, **When** the time passes, **Then** it is marked missing and no longer checked.
4. **Given** an account that uses a protocol without folders, **When** a probe is found, **Then** the page says spam placement cannot be determined.

---

### User Story 3 - Real certificates that renew (Priority: P2)

An operator requests a certificate for a mail host. Iris obtains it from a public authority, installs it on the nodes and renews it before it expires.

**Why this priority**: An expired certificate stops or weakens encrypted mail, and today it is entirely manual.

**Independent Test**: Obtain a certificate from the authority's test service, see it served by a listener, and force a renewal.

**Acceptance Scenarios**:

1. **Given** a configured Cloudflare account, **When** a certificate is requested, **Then** its status goes from pending to active, or to failed with the reason.
2. **Given** an active certificate, **When** it is issued or renewed, **Then** every node has it within 2 minutes and new connections use it.
3. **Given** a certificate with less than 30 days left, **When** the daily check runs, **Then** it is renewed; if that fails, the old one stays in use and the failure is visible.
4. **Given** "active" certificates from earlier versions, **When** the new version starts, **Then** they are labelled simulated, not active.
5. **Given** repeated failures, **When** Iris retries, **Then** it stays within the authority's limits.

---

### User Story 4 - Notifications reach people (Priority: P3)

An administrator sets up email or a webhook and gets a test message.

**Why this priority**: Alerting (spec 015) depends on it, but it has limited value alone.

**Independent Test**: Configure each channel against a test receiver and send a test.

**Acceptance Scenarios**:

1. **Given** a configured email channel, **When** a test is sent, **Then** it arrives, or the page shows the server's error.
2. **Given** a webhook with a signing secret, **When** a test is sent, **Then** the receiver can verify its origin.
3. **Given** a saved channel, **When** it is viewed later, **Then** its secrets are not shown.

---

### User Story 5 - Data retention really runs (Priority: P3)

An operator's retention settings delete and compress old data.

**Why this priority**: Storage grows without limit today, but slowly.

**Independent Test**: Set a short retention, insert old data, run it, and see the data removed.

**Acceptance Scenarios**:

1. **Given** a saved policy, **When** retention runs, **Then** data older than the limit is removed and the result shows how much.
2. **Given** an upgrade from a version where retention never ran, **When** the new version starts, **Then** nothing is deleted until an administrator confirms once.

### Edge Cases

- Injection with several recipients where some are suppressed or rejected.
- Mail server accepted the message but the answer to the sender was lost: a retry may duplicate it.
- Two nodes must not both request the same certificate or check the same probe.
- The leader changes during a certificate request.
- A node is offline when a certificate is renewed.
- A webhook address that redirects or never answers.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: The injection API MUST return "accepted" only after the mail server has taken responsibility for the message; otherwise it MUST return a temporary or permanent error.
- **FR-002**: Injected mail MUST get the same signing, routing, suppression and allowed-sender checks as submitted mail.
- **FR-003**: Service reload and restart MUST act on the mail server and report the real outcome and node.
- **FR-004**: Blocklist checks MUST query real lists and tell "listed", "not listed" and "unknown" apart.
- **FR-005**: Every integration MUST have a status of live, simulated or disabled, shown on its page and available through the API.
- **FR-006**: On an installation with a live mail server, no integration may be simulated unless explicitly configured.
- **FR-007**: Event processors, which nothing sends events to yet, MUST be shown as not connected, and their test MUST NOT report success.
- **FR-008**: Mailbox verification, probe sending and placement checks MUST be real for accounts using IMAP or POP3.
- **FR-009**: Unfinished probes MUST be checked automatically and expire after 24 hours.
- **FR-010**: Certificates MUST be obtained from an ACME authority using DNS validation, with the authority's test service selectable.
- **FR-011**: Private keys and DNS credentials MUST be encrypted at rest and never returned, logged, audited or put in the generated policy. On nodes, keys MUST be readable only by the mail server's account.
- **FR-012**: Certificates MUST be distributed to all nodes and renewed automatically at 30 days before expiry.
- **FR-013**: A failed renewal MUST keep the current certificate in use.
- **FR-014**: Notifications MUST support email and signed webhooks, with a test that reports the real result.
- **FR-015**: Retention MUST execute saved policies on a schedule and on demand, after a one-time confirmation on upgraded systems.
- **FR-016**: Background jobs that must run once per cluster MUST run on the leader only.
- **FR-017**: All new actions that change state MUST be audited without secrets.
- **FR-018**: The default generated policy MUST remain byte-identical.

### Key Entities

- **Integration status**: name, mode (live, simulated, disabled), reason.
- **Certificate**: domain, status, expiry, last error, issuer; its key is secret.
- **DNS provider**: name, type, secret settings.
- **Notification channel**: type, target, secret, enabled.
- **Probe**: account, token, status, placement.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: On a live installation, every function in the User Story 1 table has a real effect or returns a clear error: 0 false successes.
- **SC-002**: 100% of messages answered "accepted" by injection are found in the mail server's records in a 1,000-message test, including a mail server restart.
- **SC-003**: Correct placement is reported for at least 95% of probes within 5 minutes of arrival.
- **SC-004**: An operator gets a working certificate in under 5 minutes without using a terminal, once DNS access is set up.
- **SC-005**: No secret appears in any response, log, audit entry or generated policy in an automated scan.

## Assumptions

- **DNS provider**: Cloudflare, chosen by the owner. Access uses an API token limited to editing DNS in the needed zones, not the account-wide key. Other providers are out of scope.
- Certificate validation over HTTP is out of scope, because mail hosts often run no web server.
- Injection hands mail to a mail server on the same node, through a submission listener.
- Sending events to event processors is out of scope and needs its own spec.
- Depends on spec 009 for worker recovery and status.
- Slack, Telegram, escalation and alert rules belong to spec 015.
