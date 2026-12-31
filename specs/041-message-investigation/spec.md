# Feature Specification: Advanced Message Investigation

**Feature Branch**: `041-message-investigation` (local, nothing committed; numbers 039 and 040 were branches without a spec directory)

**Created**: 2026-12-31

**Status**: Implemented, with the deviations listed under "As built"

**Input**: User description: "Advanced message investigation. Message Search and Mail Logs are already strong foundations. Add a unified investigation page: Submission (API credential, SMTP listener, original submission time), Routing (matched routing rule, selected VMTA group, sending IP, configuration version), Authentication (DKIM signing, return address), Delivery (attempt 1 temporary refusal, attempt 2 temporary refusal, attempt 3 delivered). Additional search filters: submission ID, sending IP, SMTP username, VMTA and group, provider, cluster node, SMTP response code, delivery attempt count, configuration version. Historical routing decisions should be recorded when they occur, since the current configuration may differ."

## Why

When someone asks "what happened to this message?", the answer is spread over Mail Logs, Message Search, Routing Rules, Groups, DKIM and Config History, and part of it cannot be answered at all: who submitted the message and through which door is not kept, and how it was routed is only known as the name of a rule, read against today's configuration, which may no longer be the one that handled it. An operator needs one page that tells the story of one message from submission to its last attempt, with the facts as they were at that moment, and a search that can start from whatever the person asking happens to know.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - One page tells what happened to a message (Priority: P1)

An operator opens a message from Mail Logs or Message Search and sees one page in four parts, in the order things happened: **Submission** (who handed it in, through which listener or injection door, from which address, and when), **Routing** (the rule that matched, the VMTA group and VMTA chosen, the IP address it was sent from, the node that handled it, and the configuration version in force), **Authentication** (whether and with which domain and selector it was DKIM-signed, and the return address it left with) and **Delivery** (every attempt in order with time, the other server, its answer and what Iris made of it, ending in the result).

**Why this priority**: this is the feature. It turns a five-page hunt into one answer and is useful even before any new search filter exists.

**Independent Test**: send one message through a listener with a login so that a known routing rule matches and the receiving server defers it twice before accepting it; open the message and read every one of the four parts without visiting another page.

**Acceptance Scenarios**:

1. **Given** a message submitted over SMTP with a login, **When** its page is opened, **Then** Submission shows the SMTP username, the listener it came in on, the address of the submitting client and the time of submission, and never a password.
2. **Given** a message handed in through the injection API, **When** its page is opened, **Then** Submission shows the name of the credential that was used, the injection door, and the time, and never the key itself.
3. **Given** a message that a routing rule matched, **When** its page is opened, **Then** Routing shows the name of that rule, the group and VMTA that were chosen, the IP address it was sent from, the node, and the number of the configuration version that was in force, with a way to open that version.
4. **Given** a message that no rule matched, **When** its page is opened, **Then** Routing says so and names the default route that took it, or that it left by KumoMTA's own choice.
5. **Given** a message that was deferred twice and then delivered, **When** its page is opened, **Then** Delivery lists three attempts in order, the first two as temporary refusals with the server's answer and the time of the next try, the third as delivered.
6. **Given** a message that is still waiting, **When** its page is opened, **Then** Delivery shows the attempts so far and when the next one is due, and the page says the message is not finished.
7. **Given** a message that was signed, **When** its page is opened, **Then** Authentication shows the signing domain and selector and the return address; **Given** it was not signed, **Then** it says so and why if that is known (no key for the From domain).

---

### User Story 2 - The page shows the past, not the present (Priority: P1)

A routing rule is renamed, pointed at another group or deleted; a VMTA gets another IP address; a DKIM key is replaced. A week later the operator opens a message from before the change. The page shows the rule, group, VMTA, sending IP and signing identity that actually handled that message, and the configuration version of that time, not what the configuration says today.

**Why this priority**: without this the page would be confidently wrong exactly when it is needed most, after something was changed.

**Independent Test**: send a message, then change the rule's group and the VMTA's address and apply; send a second message; the first page still shows the old group and address and the older version number, the second shows the new ones.

**Acceptance Scenarios**:

1. **Given** a message handled under version 12 and a configuration that is now at version 15, **When** its page is opened, **Then** Routing shows version 12 and the values of that time, and marks that the configuration has changed since.
2. **Given** the rule that matched was deleted afterwards, **When** the page is opened, **Then** the rule is still named, marked as no longer existing.
3. **Given** a message from before this feature was installed, **When** its page is opened, **Then** the parts that were not recorded say "not recorded for this message" and nothing is filled in from today's configuration.
4. **Given** the configuration version of a message has been pruned from Config History, **When** the page is opened, **Then** the number is still shown, without a link, and the recorded values are still there.

---

### User Story 3 - Find messages by what you happen to know (Priority: P2)

Someone reports a problem and knows only one thing: the id their program got back at submission, the login it used, or that "everything through that IP fails with 421". The operator searches by submission ID, sending IP, SMTP username or credential, VMTA, group, provider, cluster node, SMTP response code, number of delivery attempts, or configuration version, alone or combined with each other and with the existing filters, and opens a result into the investigation page.

**Why this priority**: the page answers "what happened to this one"; the filters answer "which ones". They are valuable together but the page works without them.

**Independent Test**: with messages of two logins, two groups and two response codes in the log, each filter alone returns exactly the matching messages, and two filters combined return the intersection.

**Acceptance Scenarios**:

1. **Given** the id returned to a submitter, **When** it is searched, **Then** exactly the messages of that submission are found, one per recipient.
2. **Given** a sending IP and a response code such as 421, **When** both are set, **Then** only messages sent from that IP whose last answer had that code are found.
3. **Given** "at least 5 attempts", **When** it is searched, **Then** only messages tried five or more times are found, including those still waiting.
4. **Given** a configuration version, **When** it is searched, **Then** the messages handled under that version are found, so that the effect of one Apply can be reviewed.
5. **Given** a filter value that matches nothing, **When** it is searched, **Then** an empty result is shown with the filters that were applied, not an error.
6. **Given** a filter that needs facts that older messages do not have, **When** it is used, **Then** older messages are simply not found, and the page says from when these facts exist.

---

### User Story 4 - From a submission to all of its messages (Priority: P3)

One submission with twenty recipients becomes twenty messages. From the page of one of them the operator sees that it belongs to a submission of twenty, how many of them are delivered, waiting and failed, and can open any sibling.

**Why this priority**: useful for "the newsletter did not arrive" questions, but each message can already be investigated on its own.

**Independent Test**: submit one message to three recipients at three domains, let one fail; any of the three pages shows the other two with their state.

**Acceptance Scenarios**:

1. **Given** a submission with several recipients, **When** the page of one is opened, **Then** the siblings are listed with recipient and state, and each opens its own page.
2. **Given** a submission with one recipient, **When** its page is opened, **Then** no sibling list is shown.

---

### Edge Cases

- **Attempt details are switched off.** Recording every attempt is an existing setting that costs storage. With it off, Delivery shows the result, the number of attempts and the last answer, and says that the single attempts were not recorded and where to switch that on. Submission, Routing and Authentication do not depend on that setting.
- **A message handled by one node and sent through the proxy of another.** Routing shows both: the node that handled it and the sending IP, which belongs to the other node.
- **A message that moved** to another queue or node after an operator's rebind: the page shows the move as a step and the routing facts of both sides.
- **Inbound mail** (bounces, reports, inbound routes): the page shows Submission as "received from outside" with the sending server, Routing as the inbound route or bounce handling, and no DKIM signing.
- **The wizard's setup test** of a sending domain is shown as routed by "Setup test of …", as Mail Logs already does.
- **A submission that was refused** at the door (wrong login, From domain not allowed, suppressed recipient) never became a message. It is out of scope here and stays where it is shown today.
- **The record of a message arrives in pieces.** Its page may be opened while only the reception is known; the parts fill in as facts arrive, and nothing is shown as "none" that is merely "not yet known".
- **Very many attempts** (a message retried for days): the list stays readable, newest state first in the summary, all attempts reachable.
- **Retention.** When a message is removed by retention, its investigation facts go with it; nothing outlives the message.
- **A username or credential that was deleted or renamed** afterwards is shown as it was at submission.

## Requirements *(mandatory)*

### Functional Requirements

**Recording**

- **FR-001**: For every message that Iris's nodes accept for sending, the system MUST record at the time of handling: how it was submitted (SMTP listener or injection door), the identity that submitted it (SMTP username or the name of the API credential), the address of the submitting client, and the time of submission.
- **FR-002**: The system MUST record at the time of the routing decision: the routing rule that matched or that none did, the group and the VMTA that were chosen, the IP address the message is sent from, the node that handled it, and the configuration version in force on that node.
- **FR-003**: The system MUST record whether the message was DKIM-signed and with which domain and selector, and the return address it left with.
- **FR-004**: Recorded facts MUST be values of that moment (names and addresses as text), so that later renames, changes and deletions of rules, groups, VMTAs, keys, logins and credentials do not change what a message shows.
- **FR-005**: The system MUST NOT record or show secrets: no SMTP password, no API key, no DKIM private key, no return-address signing secret. It MUST NOT record message bodies or headers beyond what Mail Logs already keeps.
- **FR-006**: The system MUST record an identifier of the submission that is the one given back to the submitter, and MUST relate all messages of one submission to it.
- **FR-007**: Recording these facts MUST be one switch in Global Settings, off after an upgrade like every feature that changes the generated policy, and independent of the existing "record message details" setting. With it on, recording MUST add no extra record per message (the facts travel with the records Mail Logs already keeps) and MUST NOT delay or fail the acceptance or delivery of mail.
- **FR-007a**: While the switch is off, the generated policy MUST be exactly what it is today, and the page MUST say that facts are not being recorded and where to switch that on.
- **FR-008**: Investigation facts MUST be removed together with their message by the existing retention, and MUST be readable for as long as the message is.

**The page**

- **FR-009**: The system MUST offer one page per message with the parts Submission, Routing, Authentication and Delivery in that order, reachable from every place a message is listed (Mail Logs, Message Search, suppression and bounce evidence that names a message).
- **FR-010**: Delivery MUST list every recorded attempt in order with time, the other server, its answer including the SMTP response code, the cause Iris recognised, and the time of the next try, and MUST end in the result or say that the message is still waiting.
- **FR-011**: When single attempts were not recorded, Delivery MUST show the result, the number of attempts and the last answer, and say that attempts were not recorded.
- **FR-012**: A fact that was not recorded for a message MUST be shown as not recorded. The page MUST NOT fill it in from the current configuration.
- **FR-013**: Where a recorded name still exists in the current configuration, the page MUST offer the way to it (rule, group, VMTA, DKIM domain, credential); where it no longer exists or has changed since, the page MUST say so.
- **FR-014**: The configuration version MUST link to that version in Config History while it is kept there, and be shown as a plain number when it is not.
- **FR-015**: The page MUST show the other messages of the same submission with recipient and state when there are any.
- **FR-016**: The page MUST have an address that can be shared and opened again, and MUST be usable on a narrow screen.

**Search**

- **FR-017**: Message Search MUST accept these additional filters, each alone and in combination with each other and with the existing ones: submission ID, sending IP, SMTP username or API credential, VMTA, group, provider, cluster node, SMTP response code, number of delivery attempts (exactly, at least, at most), and configuration version.
- **FR-018**: Filters on VMTA, group, provider, node and configuration version MUST offer the known values to choose from; the others take text. A response code filter MUST accept a full code (`421`) and a class (`4xx`).
- **FR-019**: A search MUST stay within the existing limits of Message Search (time range and number of results) and MUST tell the user from when the new facts exist when a new filter is used.
- **FR-020**: The filters in use MUST be part of the page address, so that a search can be shared and repeated.

**Access**

- **FR-021**: Reading the investigation page and using the new filters MUST require the same permission as Mail Logs. Following a link to a rule, group, key, credential or configuration version requires the permission of that page, and the link is not offered without it.
- **FR-022**: The same information MUST be available to API clients as to the page.

### Key Entities

- **Message**: one recipient's copy of a submission, as Mail Logs already knows it: recipient, sender, result, attempts, last answer.
- **Submission facts**: how and by whom a message was handed in: door (listener or injection), identity (username or credential name), client address, time, submission identifier.
- **Routing decision**: what was decided for a message when it was handled: rule or none, group, VMTA, sending IP, node, configuration version.
- **Authentication facts**: signing domain and selector or "not signed", and the return address.
- **Delivery attempt**: one try to hand the message to another server: when, to whom, from which IP, the answer, the recognised cause, next try.
- **Configuration version**: the numbered applied configuration that Config History keeps; a message refers to the one in force when it was handled.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: For a message handled after installation, an operator answers "who submitted it, how was it routed, was it signed, and what did the receiving server say on each try" from one page, without opening another.
- **SC-002**: Finding a message from its submission ID, and opening its page, takes under 30 seconds for someone who has never used the page.
- **SC-003**: After any change of rules, groups, VMTAs or keys, 100% of earlier messages still show the values that handled them; none shows a value from the newer configuration.
- **SC-004**: Each new filter returns exactly the matching messages in a log of mixed mail, and a search with the new filters over the most recent week answers in about the same time as today's Message Search.
- **SC-005**: No secret appears in any recorded fact, page or API answer of this feature.
- **SC-006**: Sending throughput and acceptance of mail are not measurably lower with recording on than before, and a failure to record never refuses or delays a message.
- **SC-007**: Storage for the new facts stays small against Mail Logs: at most about one tenth more per message without attempt details.

## As built

- **API credential (FR-001, story 1 scenario 2)**: not recorded. Injected mail reaches KumoMTA over SMTP from Iris, and the hand-off returns no message id that the credential could be tied to. Its page shows the listener and the SMTP login Iris used.
- **Messages of one submission (user story 4, FR-006, FR-015)**: dropped. KumoMTA gives every recipient its own id and no identifier of the batch; telling siblings by time and sender would be a guess.
- **Response code filter**: matches a message when any of its recorded answers had the code, which is what scenario 2 of user story 3 first asked for.
- **Configuration version**: attributed by time against Config History, for the whole cluster, not per node (KumoMTA's node id cannot be tied to an Iris node).
- **Attempts**: failed attempts are recorded since v0.17.0 regardless of "record message details", so Delivery lists them without that setting. Where the count of the last attempt is higher than the attempts on record, the page says so.
- **Sending IP and response code** come with every log record, so they are stored also while the switch is off, from this version on.

## Assumptions

- "Sending IP" is the public address a message leaves from, which belongs to the VMTA that was chosen; behind a proxy it is the address of the VMTA, not of the proxy.
- "Submission ID" is the identifier the submitter already gets back today (the queue id in the SMTP answer, the id in the injection answer); no new identifier is invented for submitters.
- "API credential" means the injection credential a program used to hand in mail, shown by its name. Mail handed in over SMTP shows its SMTP username instead.
- Every attempt is listed only when the existing "record message details" setting is on, because that is what stores attempts; this feature does not change that setting or its cost.
- Facts are recorded from the moment the switch is on and the configuration is applied; messages from before are not back-filled.
- A response-code filter looks at the last answer of a message. Searching the answers of single attempts stays with the existing timeline and is not a filter.
- Refused submissions that never became a message are not part of this feature.
- Message content is not stored or shown; this is about how a message travelled, not what it said.
- The page replaces the present message timeline of Message Search as the one detail view of a message; Mail Logs and Message Search stay as the lists.
- In a cluster all nodes must run the version with this feature before facts from every node are complete; until then messages handled by older nodes show "not recorded".
