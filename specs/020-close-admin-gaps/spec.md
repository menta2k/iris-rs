# Feature Specification — Close admin console gaps

**Feature Branch** `019-policy-simulator` at drafting time · **Feature** 020-close-admin-gaps

**Created** 2026-12-27 · **Status** Draft

**Input** Reconcile the operator console with the existing administration capabilities identified in the parity review.

## User Scenarios & Testing

### User Story 1 - Manage access and credentials (Priority: P1)

An operator can change a personal password. Administrators can recover another account, revise its roles, rotate mailbox and injection passwords and revoke injection access.

**Why this priority** Delayed revocation leaves unwanted access in place.

**Independent test** Use disposable accounts and verify the resulting access in a fresh session.

1. **Given** a signed-in user, **when** the current password is wrong, **then** no change occurs. With correct credentials the new password works and MFA still applies.
2. **Given** a user administrator, **when** they replace another user's roles or reset their password, **then** fresh login reflects the change and preserves unrelated account fields.
3. **Given** a credential manager, **when** creating or rotating either credential, **then** an empty password blocks submission and a valid change never reveals stored secrets. Disabling, re-enabling and deleting injection credentials each takes effect after confirmation.
4. **Given** read-only access, **when** inspecting other accounts, **then** privileged actions are unavailable and forced attempts fail without changes.

### User Story 2 - Find records beyond the first page (Priority: P1)

Operators can search all permitted records and navigate results without seeing another screen's data.

**Why this priority** Partial results can hide failures or accounts requiring action.

**Independent test** Place a unique matching record at position 125 in each list.

1. **Given** 125 stable rows, **when** paging by 50, **then** the pages contain 50, 50 and 25 distinct rows. Searching for the last row from page two returns one match on page one.
2. **Given** a slow request, **when** changing resource or filter before completion, **then** the latest selection alone determines rows, totals, errors and available actions.
3. **Given** an audit entry, **when** opening detail, **then** the operator sees the recorded outcome and safe context for that entry.

### User Story 3 - Complete configuration actions (Priority: P1)

Operators can control DKIM signing and maintain routing and processing configuration.

**Why this priority** Operators need to stop unwanted signing and retire obsolete rules.

**Independent test** Repeat built-in setup, toggle signing both ways and remove disposable records.

1. **Given** an existing custom blueprint, **when** seeding defaults twice, **then** existing content survives and the second run reports zero additions.
2. **Given** permission, **when** toggling DKIM or deleting an inbound route, subject classification or event processor, **then** persisted state matches the confirmed action. Cancellation changes nothing.
3. **Given** unavailable event processing, **when** requesting a test, **then** the console explains the limitation without reporting delivery.

### User Story 4 - Investigate delivery and configure monitoring (Priority: P2)

Operators can inspect inbox probes, review domain reports and configure system monitoring.

**Why this priority** Detailed evidence shortens investigations.

**Independent test** Open a probe and a report with multiple records, save monitor settings and simulate a notification test.

1. **Given** a selected probe, **when** opening events or raw content, **then** only that probe's evidence appears as inert text, with clear unavailable and empty states.
2. **Given** several DMARC reports, **when** viewing domain counts and opening a report, **then** counts cover all reports and every source's count, disposition, DKIM and SPF result is visible.
3. **Given** a settings writer, **when** saving enabled state, email and thresholds, **then** a reload preserves them. Testing enabled notification channels requires separate confirmation and distinguishes simulation, disabled, failed and successful delivery.

### User Story 5 - Trust live mail status (Priority: P2)

Operators can distinguish connected, reconnecting, stopped and failed live views.

**Why this priority** A silent disconnect can mislead incident responders.

**Independent test** Drop an active connection, restore it, then turn live mode off.

1. **Given** a dropped connection, **when** service returns, **then** the view reconnects automatically and reloads matching records including changes during the gap.
2. **Given** a pending retry, **when** leaving the page or switching live mode off, **then** no further reconnection occurs. Access denial stops retries and explains the required action.

### Edge Cases

- A deleted last row can empty a page. Return to the last valid page. Distinguish no matches from a failed load.
- A selected item can disappear. Close stale detail, explain the change and refresh without repeating a write.
- Repeated clicks submit once. Preserve current filters during refresh. Never claim an unapplied policy change is live.

## Requirements

### Functional Requirements

- **FR-001** Support personal password change, administrative reset and replacement of assigned roles using available roles and existing account protections.
- **FR-002** Require passwords on creation and rotation for mailbox and injection accounts. Support injection enable, disable and deletion. Preserve optional secrets on unrelated edits.
- **FR-003** Apply existing permissions to every operation, restrict mail updates to mail readers, record privileged actions and keep secrets out of responses, logs and audit detail.
- **FR-004** Provide total counts, page selection, page size and full-result search across displayed columns on Users, Audit Log, Worker Errors, Bounces, DSN, Feedback Reports, DMARC Reports, Rspamd Results and Inbox Probes. Keep existing filters and expose safe audit detail.
- **FR-005** Reset paging on search or size change, handle shrinking results and reject stale outcomes across shared lists, detail views and mail refreshes.
- **FR-006** Enable and disable DKIM, seed missing built-in blueprints, delete inbound routes, classifications and processors, and expose processor test outcomes.
- **FR-007** Confirm destructive actions with target identity, prevent duplicate submissions, show actionable failures and verify saved state without automatically applying policy.
- **FR-008** Provide on-demand raw probe text, probe events, DMARC domain totals and per-report evidence.
- **FR-009** Read and update monitor settings and test enabled notification channels independently, with accurate outcome reporting.
- **FR-010** Display actual live connection status, recover transient failures with bounded delays, refresh after recovery and stop on denial or exit.
- **FR-011** Require automated regression tests for these flows, including permissions, required inputs, response fields, paging, failure handling and action coverage. Detect incompatible changes before release.

### Key Entities

- Users have roles. Mailboxes and injection accounts have independent credentials.
- Each result page belongs to one search. Audit entries, probes and reports have associated evidence.
- Configuration actions target a named resource. Monitor settings and channel test results have separate lifecycles.

## Success Criteria

### Measurable Outcomes

- **SC-001** All US1 and US3 actions succeed for authorized operators in the acceptance suite. Denied and cancelled actions cause zero changes and no test secret appears in captured output.
- **SC-002** All nine lists pass the 125-row exercise with zero missing or duplicate rows and zero stale results after reversed completion order.
- **SC-003** All supplied probe events and report records are visible to permitted readers. Monitor settings survive reload and all four test outcomes are distinguishable.
- **SC-004** In controlled tests a detected disconnect leaves Live immediately, reconnects within 35 seconds of service restoration and creates zero retries after stop or denial.
- **SC-005** Removing a covered action, required input, result field or page total causes a regression check to fail.

## Assumptions

Existing permission, password, MFA and policy publication rules govern these workflows. The scope covers the reviewed gaps. Implementing event delivery, a new monitoring engine, historical stream replay and unrelated machine integrations is excluded. Page completeness assumes stable data during traversal.
