# Feature Specification: Tools → Self Test (System Health Doctor)

**Feature Branch**: `006-tools-self-test`

**Created**: 2026-12-24

**Status**: Draft

**Input**: User description: "Add a Tools menu with a Self Test submenu that works like a doctor command with extended functionality: check VMTA EHLO DNS records (A, PTR, MX), DKIM and SPF, TLS certificate validation — a full status of the system based on the current configuration on a single page. Extensible to hold more tools later."

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Run a system self-test and read full status on one page (Priority: P1)

An operator wants to know, at a glance, whether the deliverability-critical pieces of their running configuration are actually correct in the outside world — not just saved in iris, but reflected in DNS and TLS. They open **Tools → Self Test**, press **Run self test**, and the page enumerates everything currently configured (sending IP identities / VMTAs, DKIM signing domains, TLS policies, listeners) and reports, for each, whether its DNS, DKIM, SPF, and TLS facts check out — rolled up into a single system health verdict with per-item detail and a remediation hint for anything wrong.

**Why this priority**: This is the entire value of the feature — a one-click, whole-system diagnostic that replaces manually checking each domain/VMTA one at a time. Without it there is no feature. It is independently shippable: the Tools menu + Self Test page + report is a complete, demonstrable slice.

**Independent Test**: With a configuration that has at least one VMTA, one enabled DKIM domain, and one TLS-configured endpoint, open Tools → Self Test, run it, and confirm the page shows an aggregate verdict plus a per-item result (pass/warn/fail/unknown) for each DNS, DKIM, SPF, and TLS check with the observed value, covering every configured item.

**Acceptance Scenarios**:

1. **Given** a configuration with VMTAs, enabled DKIM domains, and TLS-configured endpoints, **When** the operator runs the self test, **Then** the page shows one aggregate status (healthy / warnings / failures) and a per-item breakdown grouped by category (DNS, DKIM, SPF, TLS) and by VMTA/domain.
2. **Given** a VMTA whose EHLO hostname resolves (A/AAAA) and whose egress IP has a PTR that resolves back to that hostname, **When** the self test runs, **Then** the VMTA's DNS checks are reported as passing with the resolved values shown.
3. **Given** an enabled DKIM domain whose published `selector._domainkey` TXT matches iris's configured public key, **When** the self test runs, **Then** its DKIM check passes; **and given** a DKIM domain with no record or a mismatched key, **Then** its DKIM check fails with a remediation hint.
4. **Given** a sending domain with no `v=spf1` TXT record, **When** the self test runs, **Then** its SPF check fails with a hint to publish an SPF record.
5. **Given** a TLS-configured listener or a per-domain egress TLS policy that requires TLS, **When** the self test runs, **Then** the certificate's chain validity, expiry, and hostname match are reported, with a warning when the certificate is near expiry.
6. **Given** any failing or warning check, **When** the operator reads it, **Then** a short, human-readable remediation hint and the observed value are shown next to it.

---

### User Story 2 - Resilient, progressive results that never hang the page (Priority: P2)

Because the self test performs many external network lookups (DNS and TLS handshakes), an operator must still get a usable report even when some targets are slow, unreachable, or misconfigured. Each check runs and fails independently; a single DNS timeout or dead host shows as that one item's failure/unknown, and the rest of the report still renders. The page shows the run is in progress and when results were produced.

**Why this priority**: Correctness of the diagnostic depends on isolation — one bad target must not blank the whole page or make the operator distrust the tool. It is independently testable by forcing one unreachable target and confirming everything else still reports.

**Independent Test**: Introduce one VMTA whose EHLO hostname does not resolve (or one unreachable TLS endpoint) and confirm the self test still completes, marks that one item failed/unknown, and renders all other items normally, with a completion timestamp.

**Acceptance Scenarios**:

1. **Given** one item whose DNS lookup times out, **When** the self test runs, **Then** that item is reported as failed/unknown with a timeout indication and every other item still reports its result.
2. **Given** a self test that takes noticeable time, **When** it is running, **Then** the page communicates that a run is in progress and, on completion, shows the time the results were produced.
3. **Given** a configuration with no items of some category (e.g. no TLS configured), **When** the self test runs, **Then** that category is shown as "nothing to check" rather than as an error.

---

### User Story 3 - Extensible Tools area, access-controlled (Priority: P3)

The "Tools" menu is introduced as a home for operator diagnostic tools, of which Self Test is the first. Access to the tools is governed by the same role-based permission model as the rest of the product, so only authorized operators can run diagnostics. The menu is structured so additional tools can be added later without rework.

**Why this priority**: Framing and access control matter but deliver no diagnostic value on their own; they ride along with US1. Separable because the menu/permission scaffold can be verified independently of the checks.

**Independent Test**: Confirm a "Tools" section appears in the navigation with "Self Test" as an item, that it is visible/usable only to users with the required permission, and that the structure accommodates a second (placeholder) tool entry without changing existing behavior.

**Acceptance Scenarios**:

1. **Given** a user with the required permission, **When** they view the navigation, **Then** a "Tools" section with a "Self Test" item is present and opens the self-test page.
2. **Given** a user without the required permission, **When** they view the navigation, **Then** the Tools → Self Test entry is not available to them and the self-test cannot be run.

---

### Edge Cases

- **Empty configuration**: no VMTAs/DKIM/TLS configured → the page runs cleanly and reports "nothing to check" per empty category, with an overall neutral/healthy verdict, not an error.
- **Partial DNS**: EHLO hostname resolves but the egress IP has no PTR → DNS group reports A as pass and PTR as fail independently.
- **Forward-confirmed reverse DNS mismatch**: PTR exists but resolves to a different hostname than the EHLO identity → reported as a warning/fail distinct from "no PTR".
- **Multiple TXT / multiple SPF records**: more than one `v=spf1` record on a domain → flagged (RFC-invalid) rather than silently passing on the first.
- **DKIM selector not configured / rotated**: configured selector differs from what is published → mismatch reported with both the expected and observed state.
- **Certificate near expiry vs expired**: near expiry is a warning; already expired, wrong hostname, or untrusted chain is a failure.
- **Self-signed / internal CA TLS endpoints**: reported as an untrusted-chain failure with the observed issuer, so operators can recognize an expected internal CA.
- **Very large configuration**: many items → the run is bounded by per-check timeouts and surfaces partial progress rather than appearing to hang.
- **Transient network failure of the diagnostic host itself**: reported as per-item unknown, not as system-wide health failure.
- **Concurrent runs / re-run**: running again replaces the previous results; a run already in progress is not duplicated.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: The system MUST present a new top-level "Tools" navigation section containing a "Self Test" item that opens a dedicated self-test page.
- **FR-002**: Access to the Tools → Self Test capability (viewing the menu item and running the test) MUST be governed by the role-based permission model; unauthorized users MUST NOT be able to run it or see its results.
- **FR-003**: The self test MUST be initiated on demand by an explicit operator action and MUST NOT run automatically on page load without the operator's action. (Automatic/scheduled runs are out of scope.)
- **FR-004**: The self test MUST derive every check target from the CURRENT active configuration (configured VMTAs, enabled DKIM domains, TLS policies, listeners, and sending domains) — the operator MUST NOT have to enter any target manually.
- **FR-005**: For each configured VMTA, the system MUST check: the EHLO hostname's forward DNS (A/AAAA) resolution; the egress IP's reverse DNS (PTR); and that the PTR resolves back to the EHLO hostname (forward-confirmed reverse DNS). Each sub-check MUST be reported independently.
- **FR-006**: For each relevant sending/EHLO domain, the system MUST check the domain's MX records and report whether any are present.
- **FR-007**: For each enabled DKIM domain, the system MUST look up the `selector._domainkey` TXT record and report whether a valid `v=DKIM1` record is published AND whether the published key matches iris's configured public key for that selector — distinguishing "no record", "record present but key mismatch", and "match".
- **FR-008**: For each sending domain, the system MUST look up the `v=spf1` TXT record and report its presence; it MUST flag the RFC-invalid case of multiple SPF records. It SHOULD report whether the SPF record plausibly authorizes the configured egress IPs.
- **FR-009**: For each endpoint where TLS is configured (listener certificates and per-domain egress TLS policies that require TLS), the system MUST validate the certificate chain, report certificate expiry (warning when within a near-expiry threshold, failure when expired), and report hostname match. Untrusted chains MUST be reported as failures with the observed issuer.
- **FR-010**: Every individual check MUST produce a discrete status of pass / warn / fail / unknown, together with the observed value(s) and, for any non-pass status, a short human-readable remediation hint.
- **FR-011**: The system MUST compute and display a single aggregate system-health verdict (healthy / warnings / failures) rolled up from the individual check statuses.
- **FR-012**: The page MUST group results by check category (DNS, DKIM, SPF, TLS) and by the VMTA/domain they belong to, with the aggregate summary presented prominently.
- **FR-013**: Each check MUST execute and fail independently: a slow, timed-out, or unreachable target for one item MUST be reported as that item's failure/unknown and MUST NOT prevent any other item's result from being produced or displayed.
- **FR-014**: Each external lookup MUST be bounded by a timeout so the overall run cannot hang indefinitely; timed-out checks are reported as unknown.
- **FR-015**: The self test MUST be strictly read-only: it MUST NOT create, modify, or delete any configuration or system state.
- **FR-016**: The page MUST indicate when a run is in progress and MUST display the timestamp at which the displayed results were produced.
- **FR-017**: When a configured category has no items (e.g. no TLS configured), that category MUST be shown as "nothing to check", not as an error or failure.
- **FR-018**: Re-running the self test MUST replace the previously displayed results; the system SHOULD avoid launching a duplicate run while one is already in progress.
- **FR-019**: The Tools navigation section MUST be structured to accommodate additional diagnostic tools in the future without altering the behavior of the Self Test item.

### Key Entities *(include if feature involves data)*

- **Self-Test Report**: The result of one on-demand run — an aggregate verdict plus the timestamp it was produced and the collection of check results it contains. Transient (produced per run); persistence/history is not required.
- **Check Result**: A single diagnostic outcome — the item it concerns (which VMTA/domain/endpoint), its category (DNS / DKIM / SPF / TLS), a status (pass / warn / fail / unknown), the observed value(s), and a remediation hint when not passing.
- **Check Target (derived)**: A configured item the report is built from — a VMTA (EHLO hostname + egress IP), a DKIM domain (domain + selector + configured public key), a sending domain, a TLS endpoint (listener cert or egress TLS-required domain). Derived from current configuration, not stored by this feature.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: From the Tools → Self Test page, an authorized operator can obtain a complete whole-system status in a single action and a single page view, with no manual target entry.
- **SC-002**: The report covers 100% of the configured VMTAs, enabled DKIM domains, sending domains, and TLS-configured endpoints present in the active configuration.
- **SC-003**: When exactly one check target is unreachable or times out, 100% of the other check results are still produced and displayed — a single failure never blanks or aborts the report.
- **SC-004**: Every non-passing check displays both the observed value and a specific remediation hint, so an operator can tell what is wrong and what to do about it without consulting other screens.
- **SC-005**: For a representative configuration (on the order of a few dozen VMTAs/domains), a run completes and shows final results within roughly 30 seconds, or shows bounded partial progress rather than appearing to hang.
- **SC-006**: Operators without the required permission can neither see nor run the self test.
- **SC-007**: Running the self test leaves the system configuration and state unchanged (verifiably read-only).

## Assumptions

- **Reuse of existing domain-readiness logic**: The single-domain MX/SPF/DKIM DNS-check capability already in the product ("Domain Readiness") is the basis for the DNS/DKIM/SPF checks here, generalized to sweep all configured items automatically; this feature extends it with A/AAAA, PTR + forward-confirmed reverse DNS, DKIM-key matching, and TLS certificate validation.
- **Near-expiry threshold**: A certificate is treated as "near expiry" when it expires within 30 days (default); expired certificates are failures. (Adjustable later; not operator-configurable in v1.)
- **Per-check timeout**: A default per-lookup timeout on the order of a few seconds bounds each DNS query and TLS handshake; the exact value is an implementation default, not operator-configurable in v1.
- **DNS resolver**: Checks use the diagnostic host's configured DNS resolution; results reflect what that host sees, which is assumed representative of public DNS for the operator's purposes.
- **Permission model**: A read-level permission gates the tool; it may reuse an existing deliverability/diagnostic read permission or introduce a dedicated tools read permission. Either satisfies FR-002.
- **Scope of "sending domain"**: Derived from configured DKIM domains and VMTA EHLO identities; the feature does not infer domains from historical traffic.
- **No history/persistence**: Reports are computed fresh per run and not stored; trend/history is out of scope for v1.
- **Out of scope** (explicitly): changing configuration from this page; scheduled/recurring runs and alerting; external reputation/blocklist (RBL/DNSBL) checks; DMARC record evaluation; load/performance testing; and any additional Tools beyond Self Test (the menu is made extensible, but only Self Test is built now).
