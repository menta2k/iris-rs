# Feature Specification: Suppression by cause

**Feature Branch**: `037-suppression-causes`
**Created**: 2026-12-30
**Status**: Draft

## Why

An operator saw mail to `gone.example`, a mistyped domain that does not exist, retried for hours: it would have waited about a week and then expired, and the address would never have been suppressed. Mail to full Gmail mailboxes behaved the same. Today a suppression is made only from a final bounce, and only if the operator wrote a text pattern that happens to match the provider's wording.

Iris should know why a delivery failed, and the operator should only decide what each cause means.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - A cause decides, not a text pattern (Priority: P1)

An operator opens one page that lists the causes of failed deliveries. For each cause they choose whether it suppresses, after how many failures within which period, and for how long. They do not write patterns for the wording of each provider.

**Why this priority**: it is the core; everything else builds on a recognised cause.

**Independent Test**: feed known server answers (a full Gmail mailbox, an unknown user at several providers, a blocked sending IP) and check that each gets its cause and that the policy of that cause is followed.

**Acceptance Scenarios**:

1. **Given** the default policies, **When** a hard bounce says the mailbox does not exist, **Then** the address is suppressed at once, as before this feature.
2. **Given** "Mailbox full" is on with 3 failures in 72 hours, **When** an address gets the third such failure within that time, **Then** it is suppressed for the first duration of that cause, and the entry names the cause and the three failures.
3. **Given** the same policy, **When** the third failure comes after 72 hours have passed since the first, **Then** the address is not suppressed.
4. **Given** an answer that says our sending IP is blocked, **When** it arrives any number of times, **Then** the recipient is never suppressed.
5. **Given** an answer that Iris cannot assign, **When** it arrives, **Then** it is treated as it is today (Iris's present judgement of hard bounces and unclear failures), and it is listed as "Not recognised" so that the operator can assign it.

---

### User Story 2 - Failed attempts count, not only final bounces (Priority: P1)

A message that the other server keeps putting off is noticed after a few tries, not when it expires days later.

**Why this priority**: without it, a full mailbox or a missing domain is seen only after about a week.

**Independent Test**: let a message be put off three times with "mailbox full" and check that the address is suppressed after the third try, while the message has not expired.

**Acceptance Scenarios**:

1. **Given** a cause that counts and is on, **When** attempts of one message fail with it, **Then** each failed attempt counts as one failure of that address.
2. **Given** a suppression was just made for an address, **When** mail for that address is still waiting, **Then** it is not tried again: it ends and is recorded as a bounce that names the cause.
3. **Given** no cause counts attempts and message details are not recorded, **When** the configuration is generated, **Then** it is the same, byte for byte, as before this feature.

---

### User Story 3 - A domain that does not exist (Priority: P1)

Mail to a domain that does not exist is refused when it is submitted, and the domain is suppressed as a whole, so the next mistyped address at it is refused as well.

**Why this priority**: it is the case that started this, and it costs retries and reputation.

**Independent Test**: submit a message to a non-existent domain: it is refused at once with a permanent answer, appears as a rejection in the mail log, and a second address at that domain is refused too.

**Acceptance Scenarios**:

1. **Given** "Domain does not exist" is on, **When** a message for such a domain is submitted, **Then** the sender gets a permanent refusal that says so, and nothing is queued.
2. **Given** the name service does not answer or answers with a temporary error, **When** a message is submitted, **Then** it is accepted as before.
3. **Given** the domain was suppressed, **When** it starts to exist, **Then** mail to it is accepted again at the latest when the suppression ends, and an operator can remove the entry earlier.
4. **Given** a domain that exists but has no mail server and no address record, or that declares it accepts no mail, **When** a message is submitted, **Then** it is treated like a domain that does not exist.

---

### User Story 4 - Try before trusting, and escalate (Priority: P2)

An operator sets a cause to "watch only" and sees for a week what it would have suppressed. Once on, an address that fails again after its suppression ended is suppressed for longer.

**Why this priority**: it makes switching a policy on safe, and repeat failures are handled without attention.

**Independent Test**: with a cause on watch, cause enough failures: nothing is suppressed, and the page counts one "would have been suppressed". With the cause on and durations 7 days, 30 days, for good: the first suppression lasts 7 days, the next 30, the third does not end.

**Acceptance Scenarios**:

1. **Given** a cause on watch, **When** its threshold is reached, **Then** no suppression is made and the event is counted and listed with the address.
2. **Given** durations of 7 days, 30 days and for good, **When** an address reaches the threshold a second time after its first suppression ended, **Then** it is suppressed for 30 days.
3. **Given** an address was delivered to successfully, **When** it fails later, **Then** earlier failures no longer count towards the threshold; the step of the escalation is kept for one year after the last suppression.

---

### User Story 5 - See the cause everywhere, and assign what Iris misses (Priority: P2)

The cause is shown next to each failure in the mail log and the message history, and on each suppression. The operator can paste a server answer to see its cause and consequence, and can assign answers with a pattern of their own.

**Why this priority**: the operator has to trust and correct the recognition.

**Independent Test**: paste an answer and read the cause; add a pattern that assigns an unrecognised answer to a cause and see that later failures follow it.

**Acceptance Scenarios**:

1. **Given** failures in the last 7 days, **When** the page is opened, **Then** each cause shows how many failures it had, how many suppressions it made, and how many it would have made on watch.
2. **Given** a pattern of the operator, **When** an answer matches it, **Then** its cause is the pattern's cause, before Iris's own recognition.
3. **Given** bounce rules from before this feature, **When** the installation is upgraded, **Then** each is kept as a pattern with a cause, and what it suppressed before it still suppresses.

---

### User Story 6 - How long mail is retried (Priority: P2)

An operator sets on the Operations Console how long a message that keeps being put off is retried before it is given up. Today that time is fixed at KumoMTA's own value of about a week and can be changed nowhere.

**Why this priority**: asked for with this feature; it bounds how long any waiting mail stays, whatever its cause.

**Independent Test**: set the time to 2 hours, let a message be put off: it expires after 2 hours and not later, and is recorded as expired.

**Acceptance Scenarios**:

1. **Given** the setting is empty, **When** the configuration is generated, **Then** it is unchanged and mail is retried as long as before.
2. **Given** the setting is 2 days, **When** it is applied, **Then** a message that is still put off 2 days after it arrived expires at its next attempt, on every node.
3. **Given** a value outside 10 minutes to 30 days, **When** it is saved, **Then** it is refused with the limits named.
4. **Given** the setting was changed, **When** it is applied, **Then** it also holds for mail that was already waiting.

### Edge Cases

- One message fails for several reasons in a row (first greylisted, then mailbox full): each attempt has its own cause.
- The same failure arrives twice from two nodes: it counts once.
- A refusal with a security or policy code (5.7.x) uses words that elsewhere describe a recipient ("Helo rejected: host not found", "sending is disabled for your account"): it is about the sender or the message and never counts against the recipient, unless it plainly says that the user is unknown.
- Another server answers with the words of our own name lookup, or our lookup fails for another name than the recipient's domain (a relay): no whole domain is suppressed.
- An address is on the list by hand or from a complaint: a cause never shortens or removes that entry.
- A cause is switched from on to off: existing suppressions stay until they end; nothing new is made.
- The policy for "Domain does not exist" is off: mail to such a domain is accepted and retried as before.
- A null sender (bounces) to a non-existent domain: refused like any other mail.
- A very large number of distinct failing addresses: counting them must not slow the recording of results.
- Mail that an operator submitted through the injection endpoints to a non-existent domain gets the same refusal, as a per-recipient failure.

## Requirements *(mandatory)*

### Functional Requirements

**Recognition**

- **FR-001**: Each failed delivery (final or put off) MUST get exactly one cause: domain does not exist; mailbox does not exist; mailbox full; mailbox disabled; refused as spam or by policy; sender blocked (our IP or domain); temporary; not recognised.
- **FR-002**: Recognition MUST use the enhanced status code first and the wording of the answer second (wording that blames the sender always wins, so that a blocked sender never suppresses a recipient), and MUST know the usual answers of Gmail, Microsoft, Yahoo, provider.example and mail.bg for these causes.
- **FR-003**: An operator MUST be able to add patterns that assign an answer to a cause; they are tried in their order before Iris's own recognition.
- **FR-004**: An operator MUST be able to enter a server answer and see its cause, what decided it (a pattern or Iris), and what would happen to the address.

**Policy**

- **FR-005**: Each cause MUST have a mode: off, watch only, on.
- **FR-006**: The causes "refused as spam or by policy", "sender blocked" and "temporary" MUST NOT suppress a recipient and offer no mode that would.
- **FR-007**: Each cause that can suppress MUST have a threshold (1 to 100 failures) and a period (up to 30 days; none when the threshold is 1).
- **FR-008**: Each such cause MUST have one to three durations, used in turn for repeated suppressions of the same address; a duration is a time or "for good". The step is forgotten one year after the last suppression.
- **FR-009**: Failures count per address and cause. A successful delivery to the address MUST discard its counted failures.
- **FR-010**: "Domain does not exist" MUST suppress the whole domain when Iris's own name lookup found it missing. When only another server says so, and for every other cause, the address is suppressed.
- **FR-011**: A cause that is off or on watch has no policy: final failures with it are judged as before this feature (the global settings for hard bounces and unclear failures), and failed attempts with it have no consequence. The same holds for "not recognised". The defaults MUST keep today's behaviour for final bounces: "mailbox does not exist" and "mailbox disabled" on at once with the duration of the global settings; "domain does not exist" on at once for 30 days; "mailbox full" on watch with 3 failures in 72 hours.
- **FR-012**: A suppression made by a cause MUST NOT shorten or replace an entry that lasts longer or was made by hand, by import or by a complaint.

**Effect on mail**

- **FR-013**: Failed attempts MUST count for causes that are on or on watch, whether or not message details are recorded.
- **FR-014**: When a suppression is made, mail still waiting for that address or domain MUST end without further delivery attempts to the recipient's server and be recorded as a bounce naming the cause, within 15 minutes or at its next attempt, whichever is first.
- **FR-015**: While "Domain does not exist" is on, mail submitted for a domain that the name service reports as not existing, as having neither a mail server nor an address, or as accepting no mail MUST be refused with a permanent answer, and recorded as a rejection with that cause.
- **FR-016**: Any other outcome of the name lookup (no answer, temporary error) MUST accept the mail. The lookup MUST NOT delay the acceptance of a message by more than 5 seconds.
- **FR-017**: If no cause counts attempts or refuses at submission and no retry time is set, the generated configuration MUST be byte-identical to that of the previous version.

**Retry time**

- **FR-023**: An operator MUST be able to set, as a setting of the whole cluster, how long a message is retried: empty (as before) or 10 minutes to 30 days. It takes effect with Apply config, also for mail already waiting.
- **FR-024**: The mail log MUST show an expired message as today, without a cause of its own: the causes are with its failed attempts. An expired message MUST NOT count towards any cause.

**Visibility**

- **FR-018**: The mail log, the message history and each suppression MUST show the cause; a suppression also shows the number of failures and the step of its duration.
- **FR-019**: The page of the causes MUST show, for the last 7 days and per cause: failures, suppressions made, and suppressions that watch only would have made, with a list of those addresses.
- **FR-020**: Changes to a policy or a pattern MUST be written to the audit log, and need the permission that bounce rules need today.

**Upgrade**

- **FR-021**: Bounce rules from before MUST be kept as patterns. A rule that suppressed keeps its threshold and duration for the answers it matches; a rule that ignored or counted as unclear keeps that effect.
- **FR-022**: In a cluster, nodes of the previous version MUST keep working until all are upgraded; a policy that needs the new version takes effect only then.

### Key Entities

- **Cause**: one of the fixed reasons a delivery fails. Has a policy.
- **Cause policy**: mode, threshold, period, durations, and whether it suppresses an address or a domain.
- **Pattern**: an operator's rule that assigns answers to a cause; ordered. Successor of a bounce rule.
- **Counted failure**: an address, a cause and a time. Discarded by a delivery or when older than the period.
- **Suppression**: as today, with the cause, the failures that led to it and the step of its duration. May now also be a whole domain.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: A message to a domain that does not exist is refused in under 5 seconds and is never queued.
- **SC-002**: An address whose mailbox is full is suppressed after the configured number of failed attempts, within 5 minutes of the last one, without waiting for the message to expire.
- **SC-003**: Of a test set of at least 60 real answers from the five named providers and from generic servers, at least 95% get the right cause, and none that says the sender is blocked suppresses a recipient.
- **SC-004**: With the default policies, every address that was suppressed by a final bounce before the upgrade is suppressed by the same bounce after it.
- **SC-005**: An operator can switch a cause from watch to on, or change its threshold, in under one minute on one page, without writing a pattern.
- **SC-006**: Recording delivery results is not slower than before by more than 10% at 200,000 messages a day.

## Assumptions

- The operator who changes policies has the permission for bounce rules; no new role.
- Suppressing a whole domain is new; such an entry applies to every address at exactly that domain, not to subdomains.
- "For good" means no end date, as a manual entry without one today.
- Addresses are verified only by real delivery attempts; checking addresses before sending is not part of this.
- Causes do not change sending rates or warm-ups; "sender blocked" only shows up in the existing statistics and alerts.
- The retry time is one value for all mail; a time per destination or per mail class is not part of this.
- The list of causes is fixed in this version; the operator cannot add causes, only patterns.
