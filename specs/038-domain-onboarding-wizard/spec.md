# Feature Specification: Sending Domain Onboarding Wizard

**Feature Branch**: `038-domain-onboarding-wizard` (not created yet; the working tree held uncommitted work of spec 037)

**Created**: 2026-12-30

**Status**: Draft

**Input**: User description: "Sending domain onboarding wizard. Create a guided workflow for adding a sending domain: 1 add domain, 2 generate DKIM keys, 3 configure DNS records, 4 verify SPF and DKIM, 5 configure DMARC, 6 configure bounce domain, 7 select VMTA group, 8 configure routing, 9 run policy simulation, 10 send test message, 11 verify delivery, 12 activate."

## Why

Today a new sending domain is set up on six pages in an order nobody is told: DKIM, Domain Health, Global Settings (bounce domain), Groups, Routing, Simulator, and then a test from a mail client. Steps are forgotten (the usual ones: no DMARC record, the routing rule never switched on, Apply config not used), and a domain starts to send real mail before anybody saw one message of it arrive signed.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Bring a domain from nothing to "DNS is right" (Priority: P1)

An operator starts "Add a sending domain", types the domain, and is led through: a DKIM key is made, the exact DNS records to publish are shown (DKIM, SPF, DMARC, and those of the bounce domain), each with a copy button and its present state, and a "Check again" that says per record what was found and what is wrong.

**Why this priority**: wrong or missing DNS is the most common reason a new domain fails; this part alone replaces most of the manual work and is useful without the rest.

**Independent Test**: start an onboarding for a domain whose DNS can be controlled; publish the records one by one and see each turn from missing to right, with the wizard refusing to call the DNS part done before DKIM and SPF are right.

**Acceptance Scenarios**:

1. **Given** a domain not yet known to Iris, **When** the operator starts an onboarding for it, **Then** Iris has generated a DKIM key pair and selector for it, without the operator supplying any key material, and the wizard shows the DKIM record to publish.
2. **Given** a domain that already has a DKIM key in Iris, **When** an onboarding is started for it, **Then** the existing key is used and nothing is replaced unless the operator asks for a new one, which Iris then generates itself.
3. **Given** the records are shown, **When** the DKIM record is published with a wrong key, **Then** the check says that the published key differs and shows the expected value.
4. **Given** the domain has an SPF record that does not allow the sending IPs of the chosen group, **When** it is checked, **Then** the wizard names the IPs that are not allowed and proposes the record.
5. **Given** the domain has no DMARC record, **When** the operator reaches the DMARC step, **Then** a starting record (`p=none` with a report address) is proposed, and the step counts as done with a warning: DMARC is recommended, not required.
6. **Given** DNS does not answer, **When** a check runs, **Then** the result is "could not be checked", never "wrong".

---

### User Story 2 - Decide where its mail goes, and prove it before real mail (Priority: P1)

The operator picks the VMTA group for the domain, the wizard makes the routing rule for it (mail whose From is of this domain goes to that group), runs a simulation that shows what the policy would do with a message of this domain, then sends one real test message to an address the operator gives and shows its fate from Mail Logs: delivered or not, through which IP, DKIM-signed with which selector.

**Why this priority**: this is the proof that the domain works end to end; without it "activate" is a guess.

**Independent Test**: with DNS in place, choose a group, run the simulation, send the test to a mailbox one controls and see the wizard show "delivered through <IP>, signed by <selector>" within a minute.

**Acceptance Scenarios**:

1. **Given** a group is chosen, **When** the simulation runs, **Then** it shows the decision (accepted), the group and the signing domain for a message from this domain, and the step is done only if all three are as expected.
2. **Given** the configuration with the new domain is not applied yet, **When** the operator reaches the test step, **Then** the wizard says so and offers Apply config; a test cannot be sent before.
3. **Given** a test message is sent, **When** it is delivered, **Then** the wizard shows the result, the sending IP, the server's answer and whether it was signed, without the operator opening Mail Logs.
4. **Given** the test is put off or bounced, **When** the wizard shows it, **Then** it shows the server's answer and its cause, and the step is not done.
5. **Given** the domain is not active yet, **When** the test is sent, **Then** it goes through the chosen group although the routing rule of the domain is still off.

---

### User Story 3 - Activate, and see at any time where each domain stands (Priority: P2)

Activation is one button that is available only when every required step is done. It switches the routing rule on, puts the domain on the Allowed From list of the submission listeners the operator chose, and asks for Apply config. A list shows every onboarding with its step and what is missing; an onboarding can be left and continued on another day or by another operator, and can be abandoned.

**Why this priority**: the guard against going live half-configured, and the overview; the first two stories already help without it.

**Independent Test**: try to activate with a failing DKIM check (refused, with the reason), fix it, activate, and see the rule on and the domain accepted on the listener after Apply config.

**Acceptance Scenarios**:

1. **Given** a required step is not done, **When** the operator tries to activate, **Then** it is refused and the missing steps are named.
2. **Given** all required steps are done, **When** the operator activates, **Then** the routing rule is on, the domain is on the chosen Allowed From lists, the onboarding is marked active, and the wizard says that Apply config is needed.
3. **Given** an onboarding was left at step 5, **When** anybody with the rights opens it later, **Then** it continues at step 5 with all earlier results re-checked, not remembered: DNS that broke meanwhile shows as broken.
4. **Given** an onboarding is abandoned, **When** the operator confirms, **Then** what the wizard made and nothing else uses (the routing rule; the DKIM key if the wizard made it) is offered for removal, named one by one.
5. **Given** an active domain, **When** its DNS breaks later, **Then** that is the business of Domain Health and its alerts as today; the wizard does not deactivate anything.

---

### Edge Cases

- The domain is entered with capitals, a trailing dot, `https://` or an address (`news@example.com`): it is normalised or refused with a clear message. A domain that does not exist is refused.
- Two operators onboard the same domain: there is one onboarding per domain; the second one opens the first.
- The domain is already fully in use (has a key, a rule, sends mail): the wizard can be run over it as a check-up; it changes nothing that exists and Activate only records the state.
- The chosen group has no sending IPs or all are paused: the group step says so and is not done.
- No bounce domain is set for the cluster: the step explains that bounces then come back to the sender address, lets the operator set one (it is one setting for all domains, said plainly) or go on without.
- No listener restricts From domains: Iris cannot stop a client from submitting mail of the new domain before activation; such mail follows the existing rules. The wizard says this on the first step instead of promising otherwise.
- The test recipient is suppressed, or the test address is of a domain Iris has an inbound route for: the wizard says why the test would not prove anything and asks for another address.
- Somebody deletes the group or the rule on its own page while an onboarding is open: the step shows as not done.
- In a cluster the test is sent by the node the operator talks to; the result shows which node sent it.

## Requirements *(mandatory)*

### Functional Requirements

**The onboarding**

- **FR-001**: An operator MUST be able to start an onboarding for a domain; there is at most one per domain. Input is normalised to a lower-case domain name; what is not a domain is refused.
- **FR-002**: An onboarding MUST keep: the domain, who started it and when, the choices made (group, listeners, test address, whether DMARC and the bounce domain were consciously skipped), what the wizard itself created, and its state: in progress, active or abandoned.
- **FR-003**: The state of each step MUST be derived from the real configuration and fresh checks each time it is shown, not from a remembered tick. Only choices and the result of the test message are stored.
- **FR-004**: The wizard MUST show all twelve steps with one of: done, done with a warning, not done, cannot be checked; and for a step that is not done, what is missing, in words.
- **FR-005**: Steps MUST be usable in any order where that makes sense (DNS can be published while the group is chosen); only the test needs the applied configuration, and activation needs all required steps.

**Steps**

- **FR-006** (1 Add domain): creates the onboarding; refuses a domain that does not exist in DNS, with the same rule as for mail (a failing name service refuses nothing).
- **FR-007** (2 DKIM keys): the key pair is generated inside Iris during the onboarding, with a selector Iris proposes and the operator may change; the wizard has no upload or import of a key. The private key is encrypted and handled as every DKIM key today, is never shown and never leaves Iris; only the public key appears, in the DNS record to publish. If the domain already has a key in Iris, the wizard uses it and offers "generate a new one", which follows the existing safe replacement (the old key keeps signing until the new record is seen in DNS).
- **FR-008** (3 DNS records): shows every record to publish (name, type, value) for DKIM, SPF, DMARC and the bounce domain, each copyable and each with its present state.
- **FR-009** (4 Verify SPF and DKIM): required. DKIM: the published key equals ours. SPF: one record, syntactically valid, allowing every sending IP of the chosen group (before a group is chosen: of all groups, as a warning).
- **FR-010** (5 DMARC): recommended. Missing or invalid is a warning with a proposed record; the operator may go on.
- **FR-011** (6 Bounce domain): shows the cluster's bounce domain and the state of its records; lets an operator with the right to change settings set it; may be skipped with a warning.
- **FR-012** (7 VMTA group): required; the group must have at least one usable sending IP.
- **FR-013** (8 Routing): the wizard creates one routing rule "mail from this domain goes to this group", switched off until activation, named after the domain; if the operator already has a rule that sends this domain's mail to the group, that one counts.
- **FR-014** (9 Simulation): required; runs the saved policy on a message from this domain (before activation: the wizard's test message, which takes the route real mail takes afterwards) and must show: accepted, the chosen group, signed for this domain.
- **FR-015** (10 Test message): sends one message from an address of this domain to an address the operator gives, through the chosen group, also while the domain is not active. At most 5 tests per onboarding per hour.
- **FR-016** (11 Verify delivery): shows the fate of the last test from the mail log: delivered, put off (with answer and cause) or bounced, and the VMTA used. Required: delivered. Whether it is signed is established by the simulation (FR-014): the mail log does not record signatures.
- **FR-017** (12 Activate): only with all required steps done; switches the rule on, adds the domain to the Allowed From list of the chosen listeners that have such a list, records who and when; needs Apply config and says so.

**Around it**

- **FR-018**: A list of onboardings MUST show domain, state, the first step that is not done, who started it and when it last changed.
- **FR-019**: Abandoning MUST remove only what the wizard created and what nothing else uses, after naming each item; never anything that existed before.
- **FR-020**: Each step that changes something needs the right that the same change needs on its own page (DKIM, routing, settings, …); seeing an onboarding needs the right to see DKIM domains. Starting, activating and abandoning are recorded in the audit log.
- **FR-021**: Everything the wizard makes MUST be an ordinary object (DKIM domain, routing rule, listener entry) that the existing pages show and can change; there is no hidden second configuration.
- **FR-022**: An installation in which nobody uses the wizard MUST behave and render its policy exactly as before.
- **FR-023**: No secret (DKIM private key, injection password) is shown, stored in the onboarding, or written to the audit log.

### Key Entities

- **Onboarding**: one per domain; choices, what it created, state, who and when.
- **Step state**: computed; status, what is missing, what to do.
- **Test message**: the last tests of an onboarding: when, to whom, by which node, and its message id to find its fate.
- **Sender-domain routing rule**: a routing rule that matches the domain of the From address.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: An operator who has the DNS access brings a new domain to "active" in one sitting of under 15 minutes of own work (not counting DNS propagation), without opening another page of Iris.
- **SC-002**: A domain cannot be activated while its DKIM or SPF check fails or no test message was delivered signed: 0 exceptions in testing.
- **SC-003**: For every step that is not done, the wizard names what is missing; a test person not familiar with Iris can say what to do next in 9 of 10 states shown.
- **SC-004**: An onboarding left for days shows the true present state within 10 seconds of opening.
- **SC-005**: With the wizard unused, the generated policy of an existing installation is byte-identical to before.

## Assumptions

- A "sending domain" stays what it is today: a domain with an enabled DKIM key. No new kind of object replaces that.
- The bounce domain is one cluster-wide setting (signed return addresses); a bounce domain per sending domain is out of scope.
- DNS is published by the operator at their DNS provider; Iris shows and checks records and does not write to any DNS provider.
- "Verify delivery" means accepted by the receiving server as the mail log shows. Whether it landed in the inbox or in spam is the business of the existing inbox-placement probes; the wizard links to them and does not require them.
- Routing by the domain of the From address does not exist yet and is added as a new kind of routing rule; an older node cannot run a policy that uses it, so in a cluster all nodes are updated before the first activation.
- Warm-up of new IPs, blueprints and per-domain rate limits are not part of the wizard; it links to Warm-up when the chosen group has an IP in warm-up.
- One language (English) and the existing look of the admin interface.
