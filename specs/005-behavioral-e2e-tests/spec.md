# Feature Specification: Behavioral e2e & Integration Tests (KumoMTA honors generated config)

**Feature Branch**: `005-behavioral-e2e-tests`

**Created**: 2026-12-23

**Status**: Draft

**Input**: User description: "Verify KumoMTA actually honors iris-generated configuration (not just that iris renders it). Two passes — standalone and cluster. Don't lock the tests to one infrastructure; the maintainer may provide KVMs."

## Overview

Today's automated tests prove that iris *renders* a correct KumoMTA policy (golden, determinism, lint) and that the REST API accepts configuration. They stop at the boundary of the running mail server: nothing proves that a live KumoMTA, loaded with an iris-generated policy, actually *behaves* the way the configuration intends. This feature adds **black-box behavioral verification**: configure a feature through iris → apply/reload the mail server → drive real SMTP/HTTP traffic → assert the observable outcome matches the configured intent, and that the mail server loaded the policy without error.

The suite runs in **two passes**: a single-node **standalone** pass and a multi-node **cluster** pass. It is deliberately **environment-agnostic** — the same scenarios run against a local container stack today and against operator-provided virtual machines or bare hosts later, without rewriting the scenarios.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Standalone outbound behavior matches configured intent (Priority: P1)

As an iris maintainer, I configure listeners, routing, VMTAs, DKIM and TLS through the iris API, apply the config to a real KumoMTA, send real mail, and confirm the mail server behaves exactly as configured — so I know a green render is also a working deployment.

**Why this priority**: This is the core promise of the whole feature — "the config we generate actually works." Without it, every render test is only a proxy. It is the MVP: one standalone environment plus this journey already delivers trustworthy proof that iris-driven KumoMTA deployments function.

**Independent Test**: Bring up one standalone environment, run only this journey's scenarios, and confirm each configured outbound behavior is observed on the wire or in the mail server's own state — with no cluster and no inbound/bounce features required.

**Acceptance Scenarios**:

1. **Given** a freshly applied iris config, **When** the mail server loads it, **Then** it starts/reloads with no policy error and the policy it loaded matches the checksum iris reported in its preview.
2. **Given** a listener configured with a specific bind/port and TLS mode, **When** a client connects, **Then** the listener answers on that bind/port, offers the configured TLS behavior, and requires SMTP AUTH when configured (and rejects unauthenticated relay when auth is required).
3. **Given** a routing rule that pins a matching message to a named egress pool/source, **When** such a message is sent, **Then** it egresses from the configured source (observed egress IP/identity), and a non-matching message does not.
4. **Given** a VMTA with a configured EHLO identity, outbound TLS mode, and an optional SOCKS5 proxy, **When** it delivers a message, **Then** the configured EHLO identity appears on the wire, the TLS mode is enforced, and (when a proxy is configured) the connection is made through that proxy.
5. **Given** a DKIM signing domain and selector, **When** a message leaves for that domain, **Then** the message carries a DKIM signature with that selector that verifies against the published key, and the private key never appears in the generated policy (only a mode-restricted key file on disk).
6. **Given** a per-domain outbound TLS policy, **When** mail is sent to that domain, **Then** the configured TLS behavior is enforced for that domain's deliveries.

---

### User Story 2 - Standalone bounce → auto-suppression loop works end to end (Priority: P1)

As an iris maintainer, I confirm that the VERP return-path rewrite, async bounce capture, recipient correlation, auto-suppression, and the SMTP-time suppression gate form a closed loop against a real mail server — so the deliverability-protection feature is proven, not just rendered.

**Why this priority**: This loop spans the most moving parts (envelope rewrite, inbound bounce handling, correlation, Valkey suppression, SMTP-time enforcement) and is the highest-value correctness guarantee for mass sending. A rendering test cannot prove it; only live traffic can.

**Independent Test**: On one standalone environment, inject a message, force the receiver to reject on a later attempt, and confirm the async bounce is caught via the VERP address, correlated, the recipient suppressed, and a subsequent send to that recipient rejected at SMTP time — with no other features exercised.

**Acceptance Scenarios**:

1. **Given** VERP is configured with a bounce domain (and per-From-domain overrides), **When** a message is injected, **Then** its envelope return-path is rewritten to the `b+<hmac>.<msgid>@<bounce_domain>` form and the bounce domain resolves to a route the mail server accepts.
2. **Given** a message whose delivery is forced to fail asynchronously, **When** the receiver emits a bounce to the VERP return-path, **Then** iris captures and parses it, correlates it to the original message, and records the bounce.
3. **Given** a bounce classified as permanent, **When** it is processed, **Then** the recipient is auto-suppressed, and a subsequent attempt to send to that recipient is rejected at SMTP time by the suppression gate.
4. **Given** bounce-classification rules mapping specific receiver responses to actions, **When** a receiver returns a response such as `5.1.1` versus `5.2.2`, **Then** the configured action is taken (e.g. suppress versus retry).

---

### User Story 3 - Standalone inbound delivery and spam enrichment behave as configured (Priority: P2)

As an iris maintainer, I confirm inbound routes actually deliver to maildir and webhook destinations and that rspamd enrichment and fail-open behavior work against a real scanner — so inbound features are proven in practice.

**Why this priority**: Inbound maildir/webhook delivery and rspamd enrichment are user-visible deliverables whose render tests can't prove real delivery, signing, retry, or fail-open. Important, but the outbound and bounce loops (P1) are the foundation.

**Independent Test**: On one standalone environment, configure a maildir route, a signed webhook route, and a scanned route; deliver mail to each; and confirm the file is written, the webhook POST is received and verifiable, and the spam headers/stream reflect the verdict — with scanner-down fail-open asserted separately.

**Acceptance Scenarios**:

1. **Given** an inbound maildir route with a templated path, **When** mail arrives for it, **Then** a message file is written at the expected templated path with secure directory/file modes.
2. **Given** an inbound webhook route with signing enabled, **When** mail arrives for it, **Then** the configured endpoint receives an HTTP POST of the raw message (message/rfc822) carrying a signature header that verifies with the route's secret, and a non-success response causes a retry.
3. **Given** a route with spam scanning in tag mode and a reachable scanner, **When** mail arrives, **Then** the message gains the spam score/action/status headers reflecting the scanner's verdict and a scan-result record is streamed to iris.
4. **Given** a route with spam scanning enabled and the scanner unreachable, **When** mail arrives, **Then** the message is never blocked or dropped (strict fail-open).

---

### User Story 4 - Service lifecycle control applies config predictably (Priority: P2)

As an iris maintainer, I confirm that reload applies new config without dropping live traffic and that restart brings the mail server back on the new config — so operators can trust the apply controls.

**Why this priority**: Operators rely on reload/restart; the difference (hot reload vs. full restart, and in-flight connection handling) is behavioral and must be observed against a live process.

**Independent Test**: On one standalone environment, change config, trigger a reload while a connection is active, and confirm the connection survives and the new behavior is live; then trigger a restart and confirm the process returns on the new config.

**Acceptance Scenarios**:

1. **Given** a config change and an in-flight SMTP session, **When** a reload is triggered, **Then** the in-flight session is not dropped and subsequent traffic reflects the new config.
2. **Given** a config change, **When** a restart is triggered, **Then** the mail server process is bounced and comes back serving the new config with no policy error.

---

### User Story 5 - The same suite runs on any provided environment (Priority: P2)

As an iris maintainer, I run the identical behavioral suite against either a local container stack or operator-provided virtual machines/hosts, with no change to the scenarios — so the tests are not locked to one infrastructure and can use real KVMs when available.

**Why this priority**: The maintainer explicitly requires infrastructure independence and intends to supply KVMs. Portability is what lets the P1/P2 behavioral proofs run in more faithful environments without duplicating the scenarios. It is P2 because the default container provider is enough to deliver value first.

**Independent Test**: Point the suite at a second environment type (e.g. hosts reached over SSH) using only configuration, run the standalone pass, and confirm the same scenarios pass (or capability-skip) without edits to the scenarios themselves.

**Acceptance Scenarios**:

1. **Given** two environment providers (a local stack and operator-provided hosts), **When** the standalone pass runs against each, **Then** the same scenario set executes against both with no scenario-level changes.
2. **Given** a provider that cannot satisfy a capability a scenario needs (e.g. no SOCKS proxy), **When** the suite runs, **Then** only the scenarios requiring that capability are skipped — with a recorded reason — and the rest run.
3. **Given** any provider, **When** the suite starts and finishes, **Then** the environment is brought up and torn down cleanly with no leftover state that would affect a rerun.

---

### User Story 6 - Cluster config propagation and secret materialization behave correctly (Priority: P3)

As an iris maintainer, I confirm that a config change on one cluster node is adopted by all nodes and that per-node secrets are materialized locally without ever entering the shared snapshot — so clustered deployments are proven to converge safely.

**Why this priority**: Cluster behavior builds on a working standalone pass; it is essential for HA deployments but second in sequence. Propagation and secret handling are the highest-risk cluster behaviors.

**Independent Test**: On a multi-node environment, change config on one node and confirm every node advances its config epoch and then serves the new behavior; and confirm each node has its own mode-restricted secret files while the published snapshot contains no plaintext secrets.

**Acceptance Scenarios**:

1. **Given** a running cluster, **When** config is changed on one node, **Then** all nodes advance to the new config epoch and each node's live behavior reflects the change.
2. **Given** DKIM/webhook/VERP secrets in use, **When** config propagates, **Then** each node materializes the needed secrets to local mode-restricted files, behavior is consistent across nodes, and the cluster-published snapshot contains no plaintext secret material.

---

### User Story 7 - Cluster-wide sending limits and source pinning hold across nodes (Priority: P3)

As an iris maintainer, I confirm that a per-domain sending limit set once is enforced as an aggregate across all nodes, and that a single message stays on one egress source across retries — so mass-sending reputation controls work cluster-wide, not per-node.

**Why this priority**: These are the cluster-specific throughput/reputation guarantees that distinguish the clustered product; they can only be observed with multiple nodes under real traffic.

**Independent Test**: On a multi-node environment, set one per-domain limit, generate traffic across all nodes, and confirm the aggregate send rate is capped (not multiplied per node); separately, force retries on one message and confirm it uses the same egress source each attempt.

**Acceptance Scenarios**:

1. **Given** a per-domain egress limit configured once for the cluster, **When** traffic to that domain is generated from all nodes, **Then** the combined send rate to that domain does not exceed the configured limit.
2. **Given** an egress pool with multiple sources, **When** one message is retried several times, **Then** every attempt uses the same egress source (stable pinning), while different messages may spread across sources.

---

### User Story 8 - Cluster degraded-mode and leadership gating behave safely (Priority: P3)

As an iris maintainer, I confirm that when the shared database is unavailable the cluster refuses unsafe config writes and that nodes reconcile correctly once it returns — so a partial outage cannot corrupt or diverge configuration.

**Why this priority**: Failure-mode correctness is critical for HA trust but is the last behavioral layer, depending on all the above.

**Independent Test**: On a multi-node environment, take the shared database offline, attempt a config change, confirm it is gated/refused as designed, then restore the database and confirm nodes reconcile from the stored config state.

**Acceptance Scenarios**:

1. **Given** the shared database is offline, **When** a config change is attempted, **Then** it is gated/refused per the cluster's degraded-mode policy rather than producing divergent state.
2. **Given** the database is restored after an outage, **When** nodes reconcile, **Then** they converge to the stored config state with no manual intervention.

---

### Edge Cases

- **Scanner down vs. scanner slow**: fail-open MUST hold for both an unreachable scanner and a timing-out scanner; neither blocks or drops mail.
- **Reload with invalid pending config**: if the pending config fails lint, the live mail server MUST keep serving the last-good config and the scenario asserts no disruption.
- **Partial provider capability**: a provider missing an observation channel (e.g. cannot read the mail server's internal metrics) MUST cause only the scenarios needing that channel to skip, not fail.
- **Bounce for an unknown/forged VERP address**: a bounce whose VERP authenticator does not verify MUST NOT suppress any recipient.
- **Clock/timing**: rate-limit and warmup assertions MUST use explicit observation windows so they are not flaky under normal scheduling jitter.
- **Teardown after failure**: an aborted scenario MUST still release its environment and leave no state that breaks the next run.
- **Cluster split during propagation**: a node that is unreachable during a config change MUST converge once reachable, not serve stale behavior indefinitely.

## Requirements *(mandatory)*

### Functional Requirements

**Scope & structure**

- **FR-001**: The suite MUST verify observable mail-server *behavior* resulting from iris-generated configuration, not only the rendered policy text.
- **FR-002**: The suite MUST be organized in two passes: a single-node **standalone** pass and a multi-node **cluster** pass, where the cluster pass builds on the standalone scenarios.
- **FR-003**: Every scenario MUST be independently runnable and selectable, with clean setup and teardown and no cross-scenario state leakage.
- **FR-004**: Every scenario MUST be tagged with (a) standalone vs. cluster, and (b) whether it requires live infrastructure (real mail server / message store / cache / scanner) versus being runnable without it.

**Behavioral coverage (standalone)**

- **FR-005**: The suite MUST assert that after an apply the mail server loads the policy with no error and that the loaded policy corresponds to the checksum iris reported at preview time.
- **FR-006**: The suite MUST assert listener bring-up on the configured bind/port, the configured TLS behavior, and that SMTP AUTH is required when configured.
- **FR-007**: The suite MUST assert that routing rules send matching mail from the configured egress pool/source and that non-matching mail does not.
- **FR-008**: The suite MUST assert VMTA egress behavior: configured EHLO identity on the wire, enforced outbound TLS mode, and use of a configured SOCKS5 proxy when present.
- **FR-009**: The suite MUST assert that outbound mail is DKIM-signed with the configured selector, that the signature verifies, and that no DKIM private key appears in the generated policy.
- **FR-010**: The suite MUST assert that a per-domain outbound TLS policy is enforced on delivery to that domain.
- **FR-011**: The suite MUST assert the full VERP bounce loop: return-path rewrite, acceptance of mail to the bounce domain, async bounce capture and parse, correlation to the original message, auto-suppression of the recipient, and SMTP-time rejection of the suppressed recipient on a later send.
- **FR-012**: The suite MUST assert that bounce-classification rules map specific receiver responses to the configured actions (e.g. suppress vs. retry).
- **FR-013**: The suite MUST assert inbound maildir delivery writes the message at the configured templated path with secure directory/file modes.
- **FR-014**: The suite MUST assert inbound webhook delivery POSTs the raw message with the correct content type and a verifiable signature header, and retries on a non-success response.
- **FR-015**: The suite MUST assert rspamd enrichment adds the configured spam headers per verdict and per route mode and streams a scan-result record to iris.
- **FR-016**: The suite MUST assert strict fail-open: when the scanner is unreachable or unresponsive, mail is never blocked or dropped.
- **FR-017**: The suite MUST assert the suppression gate rejects a suppressed recipient at SMTP time.
- **FR-018**: The suite MUST assert reload applies new config without dropping an in-flight session, and restart returns the mail server on the new config.

**Behavioral coverage (cluster)**

- **FR-019**: The suite MUST assert that a config change on one node is adopted by all nodes (config epoch advances and live behavior changes on every node).
- **FR-020**: The suite MUST assert that per-node secrets (DKIM/webhook/VERP) are materialized to local mode-restricted files, that behavior is consistent across nodes, and that the cluster-published snapshot contains no plaintext secret material.
- **FR-021**: The suite MUST assert that a per-domain egress limit configured once caps the *aggregate* send rate across all nodes rather than being enforced independently per node.
- **FR-022**: The suite MUST assert stable egress-source pinning: a single message stays on one egress source across retries, while distinct messages may spread across sources.
- **FR-023**: The suite MUST assert degraded-mode gating when the shared database is offline, and correct reconciliation from stored config state once it returns.

**Environment independence**

- **FR-024**: The suite MUST execute scenarios through a pluggable environment-provider abstraction so the same scenarios run unchanged against (a) a local container stack and (b) operator-provided virtual machines / hosts reached over a remote-access channel.
- **FR-025**: Scenarios MUST NOT assume a specific infrastructure (e.g. containers); any infrastructure-specific operation MUST be obtained from the provider.
- **FR-026**: The provider abstraction MUST supply, at minimum: environment bring-up/teardown; the iris API endpoint(s); SMTP and HTTP injection endpoints; a way to inject messages; a way to force specific delivery failures/bounces; and a way to read side effects (maildir files, webhook captures, mail-server logs, mail-server metrics, cache keys, and database rows).
- **FR-027**: Each scenario MUST declare the provider capabilities it requires, and a scenario whose capabilities a provider cannot satisfy MUST be skipped individually (with a recorded reason), never failing the whole suite.
- **FR-028**: The suite MUST reuse existing standalone and cluster harness fixtures where they already provide the needed capability, rather than duplicating them.

**Security, determinism, observability**

- **FR-029**: The suite MUST assert that secrets (DKIM keys, VERP HMAC key, webhook signing secrets) never appear in plaintext in the generated policy or the cluster-published snapshot.
- **FR-030**: Timing-sensitive assertions (rate limits, warmup, retries) MUST use explicit observation windows and tolerances so they are deterministic under normal scheduling jitter.
- **FR-031**: On any scenario failure, the suite MUST capture diagnostic artifacts — at least the loaded policy, mail-server logs, and the relevant metrics — tied to that scenario.
- **FR-032**: The suite MUST leave the unconfigured/default behavior unchanged; introducing these tests MUST NOT alter iris's rendered default policy or require new always-on runtime features.

### Key Entities *(include if feature involves data)*

- **Scenario**: One behavioral check — its configuration steps, the traffic it generates, the outcome it asserts, its pass (standalone/cluster), its live-infra tag, and the provider capabilities it requires.
- **Environment Provider**: An implementation that brings an environment up/down and exposes the endpoints, injection points, failure-injection controls, and observation channels a scenario needs. Declares the capabilities it supports.
- **Capability**: A named facility a scenario may require (e.g. SOCKS proxy, scanner, multi-node, metrics read, maildir read) used to match scenarios to providers.
- **Observation**: A reading taken from the environment to evaluate an assertion (wire capture, delivered file, webhook capture, header, log line, metric value, cache key, database row).
- **Failure Injection**: A controlled fault a scenario triggers (forced bounce/response code, scanner outage, database outage, retry forcing).
- **Diagnostic Bundle**: The artifacts captured on failure (loaded policy, logs, metrics) associated with a scenario run.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: 100% of the behavioral scenarios listed in this spec's user stories are implemented and pass against at least one standalone environment and (for cluster scenarios) at least one multi-node environment.
- **SC-002**: The standalone behavioral scenarios cover every outbound, inbound, bounce/suppression, and service-control behavior enumerated in User Stories 1–4 (no listed behavior left unverified).
- **SC-003**: The identical scenario set runs against at least two distinct environment providers with zero scenario-level edits; differences are expressed only as capability-gated skips.
- **SC-004**: When a required capability is absent, only the dependent scenarios skip (with a recorded reason); the remaining scenarios still execute and report.
- **SC-005**: Every scenario is unambiguously tagged standalone/cluster and live-infra/CI-safe, and the suite can be filtered to run any single tag group.
- **SC-006**: For each behavioral guarantee, iris's own render/determinism tests and this suite agree — i.e. no scenario reveals a case where a rendered-correct policy produces incorrect runtime behavior (any such finding is a defect to fix, and is detected by this suite before release).
- **SC-007**: A failing scenario always produces a diagnostic bundle (loaded policy + logs + metrics) sufficient to identify the cause without re-running.
- **SC-008**: Introducing the suite changes none of iris's existing default-policy render/golden/determinism outputs.
- **SC-009**: A full standalone pass completes within a bounded, documented time budget on the default provider, and scenarios clean up such that an immediate rerun yields the same results.

## Assumptions

- The default environment provider is the existing local container stack (the current standalone mail-routing and cluster harnesses); operator-provided virtual machines/hosts reached over a remote-access channel are the second provider the maintainer intends to supply. The suite targets both but does not itself provision KVMs.
- Live-infrastructure scenarios run in a dedicated/opt-in job rather than blocking every change; a provider-agnostic subset may run in continuous integration where feasible. (Exact CI wiring is an implementation/planning concern.)
- A known, pinned mail-server (KumoMTA) version is used per environment so behavioral expectations are stable; upgrading that version is a deliberate, separately validated change.
- The features under test (VERP, maildir/webhook delivery, rspamd enrichment, throttles, warmup, source pinning, cluster propagation, secret materialization) already exist in iris from specs 001–004; this feature verifies their runtime behavior and does not add new product features.
- Observation channels (wire captures, metrics, logs, maildir, webhook captures, cache keys, database rows) are available in at least the default provider; providers that lack a channel cause capability-gated skips rather than failures.
- "Forcing a bounce/failure" and "forcing retries" are achievable in test environments via a controllable receiving endpoint and/or fault injection the provider exposes; the exact mechanism is left to planning.
- Existing specs 003 (config propagation) and 004 (policy parity) define the intended behaviors these scenarios assert; where this suite and those specs disagree, the specs are the source of truth and the mismatch is a defect.
