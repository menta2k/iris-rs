# Feature Specification: Domain health and suppression center

**Feature Branch**: `018-domain-health-suppressions`
**Created**: 2026-12-27
**Status**: Draft
**Input**: Roadmap brief 018: "Scheduled domain checks, DKIM rotation, suppression search, import and export, 'why is this address suppressed?', and making the Bounce Rules page take effect, which it does not today. Extends Domain Readiness, DMARC and Suppressions. Needs 009."

## User Scenarios & Testing

### User Story 1 - Answer "why is this address suppressed?" (Priority: P1)

Support enters an address and sees whether it is suppressed, since when, until when, why, and the events that led to it.

**Why this priority**: The list has no search today, so with thousands of entries nobody can answer.

**Independent Test**: Suppress an address through a hard bounce, look it up: the server's answer that caused it is shown.

**Acceptance Scenarios**:

1. **Given** an address suppressed by a bounce, **When** it is looked up, **Then** the reason, the server's answer, the time and the end are shown.
2. **Given** an address that is not suppressed, **When** it is looked up, **Then** Iris says so, with its count of temporary failures and its last results.
3. **Given** the list, **When** it is filtered by part of an address, source or reason, **Then** only matching entries are shown.

---

### User Story 2 - Move suppression lists (Priority: P2)

The operator imports a list from another system and exports the current one.

**Independent Test**: Export, delete all, import the file: the list is the same.

**Acceptance Scenarios**:

1. **Given** a CSV file with some invalid lines, **When** it is imported, **Then** valid ones are added and the others listed with line number and reason.
2. **Given** an import, **When** it is finished, **Then** the numbers of added, unchanged and refused lines are shown.
3. **Given** a filter, **When** the list is exported, **Then** the file has the matching entries.

---

### User Story 3 - Bounce rules that work (Priority: P2)

The operator decides that a certain answer of a server suppresses, does not, or counts as temporary, and from then on Iris does so.

**Why this priority**: The page exists but its rules have no effect.

**Independent Test**: Add a rule "mailbox full → suppress after 3"; after three such bounces the address is suppressed.

**Acceptance Scenarios**:

1. **Given** no own rules, **When** a bounce arrives, **Then** Iris decides as before.
2. **Given** an own rule that matches, **When** a bounce arrives, **Then** the rule decides, within 10 seconds of being saved.
3. **Given** several matching rules, **When** a bounce arrives, **Then** the one with the lowest number decides.
4. **Given** an answer text, **When** the operator tests it, **Then** the page says which rule applies and what happens.

---

### User Story 4 - Know when a sending domain breaks (Priority: P2)

Iris checks all sending domains regularly and shows since when SPF, DKIM, DMARC or MX is wrong.

**Independent Test**: Publish a different DKIM key: the next check shows the domain as failing with the reason.

**Acceptance Scenarios**:

1. **Given** sending domains, **When** a check is due, **Then** each is checked without anybody asking, at least every 6 hours.
2. **Given** a changed result, **When** the page is opened, **Then** it shows what changed and when.
3. **Given** a domain without DMARC, **When** it is checked, **Then** this is a warning with the record to publish.

---

### User Story 5 - Replace a DKIM key safely (Priority: P3)

The operator prepares a new key, publishes it, and switches when Iris can see it in the DNS.

**Independent Test**: Rotate: mail is signed with the new selector, and the old key is kept until it can be removed.

**Acceptance Scenarios**:

1. **Given** a new key that is not published yet, **When** the switch is requested, **Then** it is refused with the record to publish.
2. **Given** a published new key, **When** it is switched and applied, **Then** mail is signed with it.
3. **Given** a switch, **When** 7 days have passed, **Then** Iris says that the old record can be removed, and deletes the old private key.

### Edge Cases

- Files from Excel: byte order mark, semicolons, upper case.
- A pattern that would match everything.
- DNS does not answer: unknown, not wrong.
- Two administrators import at once.

## Requirements

### Functional Requirements

- **FR-001**: Suppressions MUST be searchable by part of an address, source, reason and state.
- **FR-002**: A lookup MUST show the entry, its cause and recent results, without regard to letter case.
- **FR-003**: Import MUST accept CSV with `address` and optional `reason`, `expires_at`, `mailclass`; at most 200,000 lines; and report each refused line, up to 100.
- **FR-004**: Import MUST NOT shorten or replace existing manual entries unless asked.
- **FR-005**: Import, export and deletion MUST be audited, with numbers and not with addresses.
- **FR-006**: Own bounce rules MUST be evaluated by number before Iris's own decision, for direct bounces and bounce messages.
- **FR-007**: The former built-in rules, which contradict the owner's decision on hard bounces, MUST be removed; the page explains Iris's own decision instead.
- **FR-008**: Sending domains MUST be checked at least every 6 hours and on request, and results kept with the time of the last change.
- **FR-009**: A new DKIM key MUST be used only after it was seen in the DNS; private keys stay encrypted.
- **FR-010**: Exported files MUST NOT run formulas when opened in a spreadsheet.

### Key Entities

- **Suppression**, **bounce rule** (number, pattern, action, attempts, duration), **domain check** (domain, results, last change), **key rotation** (domain, new selector, state).

## Success Criteria

- **SC-001**: "Why is this address suppressed?" is answered on one page in under 10 seconds.
- **SC-002**: 100,000 lines are imported in under 60 seconds.
- **SC-003**: A broken DNS record of a sending domain is visible within 6 hours.
- **SC-004**: With no own rules, 100% of bounce decisions are the same as before.

## Assumptions

- Sending domains are the domains with DKIM.
- The new key is published by the operator; Iris shows the record.
