# Feature Specification: Allowed From Domains (Submission Guardrail)

**Feature Branch**: `007-allowed-from-domains`

**Created**: 2026-12-24

**Status**: Draft

**Input**: User description: "Add a per-listener 'Allowed From domains' guardrail on submission-type SMTP listeners that prevents an authenticated sender from using a From: address whose domain is not on an authorized list — e.g. a sender authorized for example.com who typos From: no-replay@example.org is rejected with a clear 550 so they fix the mistake."

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Reject an authorized sender's mistyped From domain (Priority: P1)

An operator runs a submission service that lets an authenticated application or person hand mail
to the platform for delivery. The operator wants a safety net: that sender is only permitted to
send "as" the domains the operator has authorized. If the sender sets a `From:` address whose
domain is not on the authorized list — most often a typo such as `no-replay@example.org` instead of
`no-replay@example.com` — the submission must be refused with a clear, actionable error so the sender
notices and corrects it, rather than the message going out with a wrong or unauthorized sender
identity.

**Why this priority**: This is the entire point of the feature — catching a wrong/unauthorized
`From:` at submission time. Without it there is no guardrail. It is independently valuable and
shippable on its own.

**Independent Test**: Configure one submission listener with an allowed-From list of `example.com`.
Authenticate and submit a message with `From: no-replay@example.com` — it is accepted. Submit the same
message with `From: no-replay@example.org` — it is refused with a clear sender-not-permitted error. No
other listener or mail flow needs to exist for this test.

**Acceptance Scenarios**:

1. **Given** a submission listener whose allowed-From list is `["example.com"]`, **When** an
   authenticated sender submits a message with `From: no-replay@example.com`, **Then** the message is
   accepted and proceeds to delivery as it would today.
2. **Given** the same listener, **When** an authenticated sender submits a message with
   `From: no-replay@example.org`, **Then** the message is refused during reception with a clear
   "sender domain not permitted" error (status `550 5.7.1`) that makes the cause obvious.
3. **Given** the same listener with allowed-From list `["example.com", "example.net"]`, **When** an
   authenticated sender submits with `From: team@example.net`, **Then** the message is accepted.
4. **Given** the same listener, **When** a bounce/notification arrives with an empty (null) sender
   and no author identity to check, **Then** it is never refused by this guardrail.

---

### User Story 2 - Manage the allowed-From list per listener (Priority: P2)

An operator manages the allowed-From domains for a submission listener through the existing
listener configuration screen: adding domains the listener may send as, removing ones that no
longer apply, and leaving the list empty when no restriction is wanted. Each entry is checked for
being a well-formed domain before it can be saved, so a malformed entry cannot silently weaken or
break the guardrail.

**Why this priority**: The guardrail is only useful if operators can set it up and change it
safely. It depends on US1's behavior existing but is a distinct, separately testable slice
(configuration + validation, independent of the runtime enforcement).

**Independent Test**: Open a submission listener in the configuration UI, add `example.com`, save, and
confirm it persists and appears on the listener. Attempt to add an invalid entry (e.g. `cars .bg`
or an empty string) and confirm it is rejected at save time with a validation message.

**Acceptance Scenarios**:

1. **Given** a submission listener with an empty allowed-From list, **When** the operator adds
   `example.com` and saves, **Then** the domain is persisted on that listener and takes effect after
   the normal configuration apply/reload.
2. **Given** the editor, **When** the operator enters a syntactically invalid domain, **Then** the
   save is rejected with a clear validation error and nothing is persisted.
3. **Given** a listener that already has domains listed, **When** the operator removes all of them
   and saves, **Then** the listener returns to imposing no restriction (behaving exactly as a
   listener that never had a list).

---

### User Story 3 - No change for anything not opted in (Priority: P2)

An operator who has not configured any allowed-From list anywhere must see no change whatsoever:
every existing submission flow, inbound-MX flow, bounce/notification flow, and unauthenticated or
trusted-relay path behaves exactly as before. The feature is strictly additive and only acts where
an operator has explicitly opted a submission listener in.

**Why this priority**: Protecting existing behavior is as important as the new capability — a
guardrail that changes unrelated mail flows would be unacceptable in production. It is testable
independently by confirming no behavioral or configuration-output change when no list is set.

**Independent Test**: With no listener configured with an allowed-From list, confirm that the
rendered delivery configuration is identical to before the feature existed, and that all existing
mail flows (submission, inbound, bounces) are unaffected.

**Acceptance Scenarios**:

1. **Given** no listener has an allowed-From list, **When** the platform configuration is produced,
   **Then** it is byte-for-byte identical to the configuration produced before this feature.
2. **Given** a submission listener with an allowed-From list, **When** a session on that listener is
   NOT authenticated (where the listener permits such sessions), **Then** this guardrail does not
   apply to it.
3. **Given** an inbound-MX listener, **When** any message is received on it, **Then** this guardrail
   never applies regardless of its `From:` domain.

---

### Edge Cases

- **Null / empty sender (bounces, delivery-status notifications)**: always allowed; never refused by
  this guardrail, so bounce and notification handling is never broken.
- **Missing or unparseable `From:` header** on an authenticated submission to a listener that has a
  non-empty list: treated as "cannot be verified as permitted" and refused with the same
  `550 5.7.1` error (the guardrail fails closed for opted-in listeners).
- **`From:` with a display name** (e.g. `Cars Support <no-replay@example.com>`): the domain is taken
  from the address portion; the display name is ignored.
- **Multiple addresses in `From:`**: every author domain present must be on the allowed list;
  otherwise the message is refused.
- **Case and surrounding whitespace**: domain comparison is case-insensitive and ignores
  surrounding whitespace, so `EXAMPLE.COM` matches a listed `example.com`.
- **Subdomains**: matching is exact — a listed `example.com` does NOT implicitly authorize
  `mail.example.com`; the operator lists each domain they intend to permit.
- **Listener type**: only submission-type listeners can carry a list; the field has no effect on
  inbound-MX listeners.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: Each submission-type listener MUST support an optional, ordered-insensitive set of
  allowed `From:` domains. Inbound-MX listeners MUST NOT apply the guardrail even if such data is
  present.
- **FR-002**: When a submission listener's allowed-From set is non-empty, an authenticated message
  received on that listener whose `From:` header author domain is not in the set MUST be refused
  during reception (before the message is relayed onward) with status `550 5.7.1` and a message
  that identifies the sender domain as not permitted.
- **FR-003**: When a submission listener's allowed-From set is non-empty, an authenticated message
  whose `From:` author domain(s) are all in the set MUST be accepted and proceed exactly as it does
  today.
- **FR-004**: The guardrail MUST apply only to authenticated sessions on submission listeners. It
  MUST NOT affect unauthenticated/trusted-relay traffic, inbound-MX listeners, or the null/empty
  sender (bounces and notifications).
- **FR-005**: An empty allowed-From set MUST impose no restriction, and a configuration in which no
  listener has a non-empty set MUST produce delivery configuration that is byte-for-byte identical
  to the configuration produced before this feature existed.
- **FR-006**: Domain comparison MUST be case-insensitive, whitespace-insensitive, and exact (no
  implicit subdomain matching).
- **FR-007**: A message with a missing or unparseable `From:` header, received authenticated on a
  listener with a non-empty set, MUST be refused with the same `550 5.7.1` error (fail closed).
- **FR-008**: Operators MUST be able to view, add, and remove allowed `From:` domains for a
  submission listener through the existing listener configuration interface.
- **FR-009**: Each allowed-From domain entry MUST be validated as a syntactically well-formed domain
  when saved; an invalid entry MUST be rejected with a clear error and MUST NOT be persisted.
- **FR-010**: Managing the allowed-From list MUST be governed by the same access control as other
  listener configuration changes (operators who may edit listeners may edit this; read access
  follows listener read access).
- **FR-011**: The stored allowed-From set MUST be represented deterministically so that the produced
  delivery configuration is stable and repeatable for identical input.
- **FR-012**: A refusal caused by this guardrail MUST be observable to the operator (recorded in the
  same way other reception-time refusals are), so misconfigurations and repeated sender mistakes can
  be diagnosed.

### Key Entities *(include if feature involves data)*

- **Submission Listener (existing)**: a configured SMTP submission endpoint. Gains one new optional
  attribute — the set of allowed `From:` domains it authorizes for authenticated senders. All other
  listener attributes and behaviors are unchanged.
- **Allowed From Domain**: a single syntactically valid domain name that a submission listener
  authorizes as the `From:` author domain for authenticated submissions. Belongs to exactly one
  listener; no secret or sensitive material.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: For a submission listener with a configured allowed-From set, 100% of authenticated
  submissions whose `From:` domain is not in the set are refused, and the refusal message makes the
  cause (sender domain not permitted) clear to the sender.
- **SC-002**: For the same listener, 0% of authenticated submissions whose `From:` domain is in the
  set are refused by this guardrail (no false positives).
- **SC-003**: With no listener configured with an allowed-From set, there is 0 observable change to
  any existing mail flow and the produced delivery configuration is identical to before the feature.
- **SC-004**: An operator can add or remove an allowed domain for a listener and have it take effect
  after the standard configuration apply/reload, with no platform restart required beyond the normal
  reload.
- **SC-005**: 100% of syntactically invalid allowed-From entries are rejected at save time, before
  they can reach the running configuration.
- **SC-006**: Bounces and delivery-status notifications (null sender) are never refused by this
  guardrail.

## Assumptions

- The platform already distinguishes submission-type listeners from inbound-MX listeners and already
  establishes an authenticated identity for submission sessions; this feature reuses both.
- "Sending as a domain" is governed at the `From:` header (author) domain, which is the identity the
  recipient sees and the one a sender typos; the envelope return-path (MAIL FROM) is deliberately out
  of scope for this feature.
- Domain-level granularity is sufficient for the guardrail's purpose (preventing wrong-domain
  mistakes and unauthorized sender domains); local-part/full-address restrictions are not required.
- Exact-match (no implicit subdomain inclusion) is the least-surprising default; operators who need a
  subdomain list each domain explicitly.
- The existing listener configuration UI, listener persistence, configuration apply/reload pipeline,
  and access-control model are reused; no new access-control role or separate management surface is
  introduced.
- Fail-closed on an unverifiable `From:` for an opted-in listener is the safer default for a
  guardrail and is acceptable to operators who opt in.
