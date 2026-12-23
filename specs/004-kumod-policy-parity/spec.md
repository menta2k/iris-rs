# Feature Specification: kumod Policy Parity & Mass-Mailing Throughput

**Feature Branch**: `004-kumod-policy-parity`

**Created**: 2026-12-23

**Status**: Draft

**Input**: User description: "iris-rs kumod policy parity & mass-mailing throughput — close the valuable gaps found by comparing the iris-rs generated kumod policy against the original Go iris policy, prioritized for mass mailing: VERP envelope rewrite + bounce capture, inbound maildir/webhook delivery, rspamd scan enrichment, mass-mailing throughput (cluster-wide throttles, egress-source pinning, traffic shaping/warmup, connection limits/timeouts), and a low-overhead Redis-direct log transport. DKIM-in-config is explicitly rejected; keys stay encrypted-at-rest and materialized locally."

## User Scenarios & Testing *(mandatory)*

This feature closes gaps found by comparing the iris-rs generated kumod policy with the mature
Go iris policy. Three related findings already shipped on the current branch and are **built upon,
not reopened**: per-route scheduled-queue visibility (via kumod metrics), live queue control
(suspend/resume/bounce), and SMTP-time suppression enforcement (reading the suppression keys). The
stories below are ordered for the mass-mailing scenario: an operator sending a large campaign while
transactional mail must keep flowing, with good deliverability and a working bounce→suppress loop.

### User Story 1 - Bounces captured and auto-suppressed (Priority: P1)

As a deliverability operator running outbound campaigns, I want asynchronous bounces to come back
to the platform, be matched to the message that caused them, and automatically suppress the failing
recipient, so that the next send skips known-bad addresses and my sender reputation is protected.

**Why this priority**: This closes the loop the just-shipped suppression gate depends on. Without a
return path that captures and correlates bounces, suppressions are only ever populated by synchronous
5xx at send time; the large majority of real-world bounces arrive asynchronously (minutes to hours
later) and are silently lost today. It is the single highest-leverage deliverability gap.

**Independent Test**: Configure a bounce domain, send a message, force the downstream to reject it
asynchronously with a 5xx, and confirm the bounce is received on the platform's return path,
correlated to the original message, and the recipient appears as suppressed — after which a resend to
that recipient is rejected by the existing suppression gate.

**Acceptance Scenarios**:

1. **Given** a sending domain with a configured bounce domain, **When** an outbound message is accepted
   for relay, **Then** its envelope return-path is rewritten to a unique, verifiable per-message bounce
   address at that bounce domain.
2. **Given** a sending domain with no specific bounce domain configured, **When** an outbound message is
   accepted, **Then** the global default bounce domain is used for the return-path.
3. **Given** an outbound message whose return-path was rewritten, **When** the downstream mail server
   returns an asynchronous bounce to that return-path, **Then** the platform accepts the bounce on the
   bounce domain, verifies it is a genuine platform-issued return-path, parses it, and correlates it to
   the original message.
4. **Given** a correlated hard bounce, **When** it is processed, **Then** the bounced recipient is added
   to the suppression list, and a subsequent send to that recipient is rejected by the suppression gate.
5. **Given** a bounce address that fails verification (forged or tampered), **When** it is received,
   **Then** it is not correlated to any message and does not cause a suppression.
6. **Given** inbound mail that is not addressed to a bounce domain, **When** it is received, **Then** the
   return-path rewrite does not apply to it and it is routed normally.

---

### User Story 2 - Mass campaign without starving transactional mail, at controlled volume (Priority: P1)

As an operator, I want to run a large bulk campaign across multiple sending nodes while keeping per-domain
and per-source sending within safe limits and keeping each message on a consistent source IP, so that
transactional mail is unaffected, receiving providers don't throttle or block me, and new IPs warm up
gradually.

**Why this priority**: This is the core mass-mailing capability. Without cluster-wide limits, each node
enforces caps independently, so an N-node cluster sends N× the intended volume to a provider and gets
throttled or blocklisted. Without stable source selection, retries of one message hop between IPs,
diluting reputation. These are the features that make bulk sending safe at scale.

**Independent Test**: With limits configured, drive sustained send volume and confirm (a) aggregate send
to a target domain across all nodes stays at or below the configured cap (not cap×nodes), and (b) a single
message that is retried repeatedly stays bound to the same source IP across every attempt.

**Acceptance Scenarios**:

1. **Given** a cluster with a per-domain send limit configured, **When** multiple nodes send to the same
   destination domain simultaneously, **Then** the aggregate rate across all nodes stays at or below the
   configured limit.
2. **Given** a single-node (non-cluster) deployment, **When** the same configuration is applied, **Then**
   behavior is unchanged from today — no shared-limit machinery engages.
3. **Given** an egress pool with multiple source IPs, **When** a message is sent and then retried after a
   transient failure, **Then** every attempt for that message uses the same source IP.
4. **Given** an egress pool with a single source (or none), **When** a message is sent, **Then** source
   selection is unchanged from today.
5. **Given** a newly introduced sending IP with a warmup schedule, **When** volume is offered to it,
   **Then** the volume it accepts per period ramps up gradually according to the schedule rather than
   jumping to full volume.
6. **Given** per-source connection limits and path timeouts are configured, **When** sending, **Then**
   concurrent connections per source stay at or below the limit and stalled steps time out at the
   configured thresholds.

---

### User Story 3 - Low-overhead log delivery for high send rates (Priority: P2)

As an operator sending at high volume, I want mail event log records delivered to the platform with the
least possible per-record overhead, so that logging keeps up with the send rate and does not waste
resources during large campaigns.

**Why this priority**: Logging is already non-blocking (records are dispatched asynchronously and never
hold up the send path), so this is an optimization rather than a correctness fix — hence P2. But at
mass-mailing volume the per-record cost is multiplied by millions, and the platform already consumes log
events from a shared event stream, so delivering records straight to that stream removes a per-record
network round-trip and an intermediate hop with no loss of function.

**Independent Test**: With the low-overhead transport enabled, send a batch and confirm every expected
mail event (reception, delivery, bounce, etc.) still arrives in the platform's event stream and is
ingested into mail records exactly as before, with fewer per-record network operations than the prior
transport.

**Acceptance Scenarios**:

1. **Given** the low-overhead log transport is configured, **When** the sending engine produces a log
   record, **Then** the record is delivered directly to the platform's shared mail-event stream.
2. **Given** records delivered via the new transport, **When** the platform's log consumer runs, **Then**
   every record is ingested into mail records identically to the prior transport (same fields, same
   dedupe behavior).
3. **Given** the low-overhead transport is not configured, **When** the engine produces records, **Then**
   the existing transport continues to work unchanged.
4. **Given** either transport, **When** a record is produced, **Then** the send path is never blocked
   waiting for the record to be delivered.

---

### User Story 4 - Inbound mail actually delivered to maildir or webhook (Priority: P2)

As an operator hosting inbound routes, I want mail matched to an inbound route to actually be delivered —
written to a mailbox on disk, or posted to an application endpoint — rather than only classified, so that
inbound hosting and app-ingestion use cases work end to end.

**Why this priority**: Inbound routes are currently classified but never delivered — the route is
recognized and tagged but the message goes nowhere. This makes inbound routing non-functional. It is P2
because it serves inbound hosting rather than the primary mass-mailing (outbound) scenario.

**Independent Test**: Configure a maildir route and a webhook route, send one message to each, and confirm
the maildir message is written as a file at the expected templated path and the webhook message is
received by the endpoint as a well-formed POST whose authenticity can be verified.

**Acceptance Scenarios**:

1. **Given** an inbound route configured for maildir delivery, **When** a message matches it, **Then** the
   raw message is written to a file at the configured templated path (expanding recipient local-part and
   domain) with restrictive file and directory permissions.
2. **Given** an inbound route configured for webhook delivery, **When** a message matches it, **Then** the
   raw message is delivered to the configured endpoint as a POST, and a successful response confirms
   delivery while an unsuccessful one causes a retry.
3. **Given** a webhook route with a signing secret, **When** a message is delivered, **Then** the request
   carries a signature the receiver can use to verify the payload came from the platform.
4. **Given** a recipient that matches both an exact-address route and a domain route, **When** the message
   is delivered, **Then** the exact-address route takes precedence.
5. **Given** a message that matches no inbound route, **When** it is received, **Then** behavior is
   unchanged from today.

---

### User Story 5 - Richer spam scanning signal (Priority: P3)

As an operator, I want scanned mail to carry standard spam headers and every scan result to be recorded
for review, and I want scanning to never block mail when the scanner is down, so that I can tune
deliverability and diagnose spam issues without risking mail flow.

**Why this priority**: Per-route scan modes (off/tag/enforce) already exist and work; this enriches the
signal (headers + recorded results) to match the Go version. It is the lowest priority because the
core protective behavior is already present — this is diagnostic polish.

**Independent Test**: Send a message through a route with scanning enabled and confirm the delivered
message carries the expected spam headers reflecting the verdict, a result record is written to the
review channel, and when the scanner is made unreachable the message still flows untouched.

**Acceptance Scenarios**:

1. **Given** a route with scanning enabled, **When** a message is scanned, **Then** the message carries
   standard spam headers reflecting the score and action, consistent with the route's mode.
2. **Given** any scan, **When** it completes, **Then** a result record (message identity, action, score,
   the contributing signal names in a stable order, and reason) is written to the review channel the
   platform already consumes.
3. **Given** the scanner is unreachable or errors, **When** a message would be scanned, **Then** the
   message is not blocked or dropped — it flows as if unscanned (fail-open).
4. **Given** scanning is off for a route, **When** a message matches it, **Then** no scan headers are
   added and no scan occurs.

---

### Edge Cases

- **Forged bounce address**: a return-path that does not verify as platform-issued MUST NOT correlate to
  any message or trigger suppression (US1 #5).
- **Bounce for an already-suppressed recipient**: processing is idempotent; it does not error or create a
  duplicate suppression.
- **Message with no From domain / unexpected sender**: VERP rewrite falls back to the global default
  bounce domain; if no default is configured, the rewrite is skipped and the message sends normally.
- **Cluster shared-limit backend unavailable**: limit enforcement fails safe toward continued sending
  (does not hard-block the send path) and the condition is observable; it does not silently drop mail.
- **Egress pin target removed**: if the pinned source no longer exists in the pool on a later retry,
  selection falls back to normal behavior rather than failing the message.
- **Maildir path not writable / disk full**: delivery fails in a way that retries rather than silently
  discarding the message; permissions are never widened to force a write.
- **Webhook endpoint slow or returning errors**: delivery retries with backoff; a persistently failing
  endpoint eventually follows the normal failure/expiry path, not an infinite tight loop.
- **Log stream backend unavailable**: record delivery fails without blocking the send path; records are
  retried per the engine's existing log-dispatch behavior.
- **Scanner returns malformed output**: treated as a scanner error → fail-open (US5 #3).
- **Unconfigured feature**: any feature in this spec that is not configured emits nothing into the
  generated policy, leaving the default rendered policy byte-identical to today.

## Requirements *(mandatory)*

### Functional Requirements

#### VERP & bounce capture (US1)

- **FR-001**: The system MUST rewrite the envelope return-path of outbound/relayed mail to a unique,
  per-message bounce address at a bounce domain.
- **FR-002**: The per-message bounce address MUST be verifiable as platform-issued (carry a keyed
  authenticator derived from a server secret and the message identity) so that forged return-paths can be
  rejected.
- **FR-003**: The system MUST support a per-sending-domain bounce-domain mapping with a single global
  default used when no specific mapping matches.
- **FR-004**: The generated policy MUST accept inbound mail addressed to configured bounce domain(s) and
  route it to a bounce/DSN catcher.
- **FR-005**: The system MUST verify, parse, and correlate received bounces to the originating message
  using the authenticator and message identity encoded in the return-path.
- **FR-006**: A correlated hard bounce MUST feed the existing auto-suppression pipeline so the recipient
  becomes suppressed.
- **FR-007**: The VERP rewrite MUST apply only to outbound/relayed mail and MUST NOT apply to
  inbound-routed mail.
- **FR-008**: The VERP authenticator secret is a single server-wide key supplied to kumod as an
  operator-set environment variable (`IRIS_VERP_SECRET`), read at policy runtime. It MUST NOT be
  held, stored, or rendered by the control plane: it MUST never appear in the generated policy, any
  inter-node payload, the shared config snapshot, logs, or API responses. Rationale: the authenticator
  protects bounce-address integrity (anti-forgery), not confidentiality; a leak is recoverable by
  rotating the key, so a 12-factor env var the control plane never sees is both simpler and strictly
  safer than storing it. (This supersedes the earlier "encrypted at rest" treatment; contrast FR-032,
  where per-route webhook secrets are created through the config API and so remain encrypted at rest.)

#### Mass-mailing throughput & deliverability (US2)

- **FR-010**: The system MUST support per-domain and per-source send limits that are enforced in aggregate
  across all nodes of a cluster (a single configured limit caps total send, not per-node send).
- **FR-011**: Cluster-wide limit enforcement MUST engage only when clustering and its shared backend are
  configured; a single-node deployment MUST behave exactly as today.
- **FR-012**: When an egress pool has multiple sources, the system MUST select one source per message by a
  stable function of the message identity, so that every retry of that message uses the same source.
- **FR-013**: Single-source or unknown egress pools MUST retain today's source-selection behavior.
- **FR-014**: The system MUST support per-destination traffic shaping with IP warmup, so that configured
  new IPs ramp accepted volume gradually per a schedule and per-site limits apply.
- **FR-015**: The system MUST support per-source maximum connection counts and tunable egress-path
  timeouts (connection, greeting, sender, recipient, data, idle) with sane overridable defaults.

#### Low-overhead log transport (US3)

- **FR-020**: The system MUST support delivering mail-event log records directly to the platform's shared
  mail-event stream as the log transport.
- **FR-021**: Records delivered via this transport MUST be ingested into mail records identically to the
  prior transport (same fields and dedupe behavior), so the consumer requires no change in meaning.
- **FR-022**: The log transport MUST be selectable; when the direct-stream transport is not configured,
  the existing transport MUST continue to work unchanged.
- **FR-023**: Log record delivery MUST NOT block the send path under either transport.

#### Inbound delivery (US4)

- **FR-030**: The system MUST deliver maildir-routed inbound mail by writing the raw message to a file at a
  configured templated path (expanding recipient local-part and domain), using restrictive file and
  directory permissions.
- **FR-031**: The system MUST deliver webhook-routed inbound mail by posting the raw message to a
  configured endpoint, treating a success response as delivered and a failure as retryable.
- **FR-032**: Webhook delivery MUST support an optional per-route signing secret that produces a signature
  the receiver can verify; webhook signing secrets MUST be stored encrypted at rest and never logged,
  returned, or serialized in plaintext.
- **FR-033**: Inbound route lookup MUST prefer an exact recipient-address match over a recipient-domain
  match.
- **FR-034**: Inbound delivery MUST be additive — mail matching no inbound route behaves exactly as today.

#### rspamd scan enrichment (US5)

- **FR-040**: The system MUST add standard spam headers (score, action, and spam status) to scanned
  messages consistent with the route's scan mode.
- **FR-041**: The system MUST record each scan result (message identity, action, score, contributing
  signal names in a stable order, and reason) to the review channel the platform already consumes.
- **FR-042**: The scan probe MUST include the sender and recipient context required for accurate scoring.
- **FR-043**: Any scanner or transport error MUST fail open — the message is never blocked or dropped
  because the scanner is unavailable.

#### Cross-cutting (all stories)

- **FR-050**: Every feature in this spec MUST render into the generated policy only when configured; an
  unconfigured feature MUST emit nothing, leaving the default rendered policy byte-identical to today.
- **FR-051**: Generated policy MUST remain deterministic and pass the existing lint/validation gate for
  every configuration.
- **FR-052**: Any new configuration-management capability MUST enforce role-based access control on the
  server side.
- **FR-053**: All new input accepted at system boundaries (bounce domains, route config, limits,
  secrets) MUST be validated before use.
- **FR-054**: DKIM private keys MUST remain encrypted at rest and materialized to a local restricted-
  permission key file per node, referenced by path; the generated policy MUST NOT embed plaintext private
  keys. *(Explicit constraint; see Out of Scope.)*

### Key Entities *(include if feature involves data)*

- **Bounce domain mapping**: association of a sending domain (or a global default) to the bounce domain used
  for its outbound return-paths.
- **VERP secret**: a single server-wide key used to produce and verify the per-message return-path
  authenticator (anti-forgery, not confidentiality). Supplied to kumod as the operator-set env var
  `IRIS_VERP_SECRET`; never held or rendered by the control plane (FR-008).
- **Bounce event**: a received asynchronous bounce, once verified and correlated — carries the originating
  message identity, the failing recipient, and the bounce classification that drives suppression.
- **Egress limit**: a per-domain or per-source sending-rate limit, enforced cluster-wide when clustering is
  active.
- **Warmup schedule**: the per-IP volume ramp applied by traffic shaping.
- **Source pin**: the stable association between a message and the single egress source chosen for all its
  attempts.
- **Inbound route**: an existing classification (exact address or domain) extended with a delivery action —
  maildir (templated path) or webhook (endpoint + optional signing secret).
- **Webhook secret**: a per-route signing secret; sensitive, encrypted at rest.
- **Scan result record**: message identity, action, score, contributing signal names, and reason, written
  to the review channel.
- **Mail-event log record**: the existing mail event delivered to the shared event stream; unchanged in
  content, only its transport changes.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: After forcing an asynchronous bounce for a sent message, the failing recipient is suppressed
  and a resend to that recipient is rejected — with no manual intervention.
- **SC-002**: A forged or tampered bounce return-path never results in a suppression.
- **SC-003**: With a per-domain limit configured on an N-node cluster (N ≥ 2), aggregate send to that
  domain stays at or below the configured limit, not N× it.
- **SC-004**: A single message retried at least 3 times uses the same source IP on 100% of attempts.
- **SC-005**: A single-node deployment with this feature present produces the same observable sending
  behavior as before the feature (no regression).
- **SC-006**: A maildir-routed message is readable as a file at the expected path; a webhook-routed message
  is received by the endpoint with a signature that verifies.
- **SC-007**: With the scanner made unreachable, 100% of messages that would have been scanned are still
  delivered (fail-open), and no message is dropped.
- **SC-008**: Scanned messages carry the expected spam headers and each scan writes exactly one result
  record to the review channel.
- **SC-009**: With the direct-stream log transport enabled, every expected mail event still arrives in the
  platform's mail records, delivered with fewer per-record network operations than the prior transport.
- **SC-010**: For the default (no feature configured) configuration, the rendered policy is byte-identical
  to the pre-feature output and the existing determinism/lint tests pass unchanged.
- **SC-011**: No new secret (VERP, webhook) ever appears in plaintext in logs, API responses, inter-node
  payloads, or the shared config snapshot.

## Assumptions

- The already-shipped suppression gate, per-route queue visibility, and live queue control remain in place
  and are the consumers/foundation this feature builds on (the suppression gate consumes US1's output).
- The platform already runs a shared mail-event stream that the log consumer drains; US3 delivers records
  to that same stream rather than introducing a new ingestion path.
- A bounce classified as "hard" is the trigger for auto-suppression; soft/transient bounces follow the
  engine's normal retry behavior and do not suppress.
- The per-message return-path authenticator is a truncated keyed hash over the message identity; 16
  characters is assumed sufficient to deter forgery for this purpose (documented default, tunable).
- Cluster-wide limits and the shared log stream use the platform's existing clustered data store; no new
  infrastructure dependency is introduced.
- "Standard spam headers" means the conventional spam score / status / action headers; exact header names
  follow the Go iris precedent.
- RBAC roles for any new configuration surfaces reuse the existing permission model rather than defining a
  new one.

## Dependencies

- The existing suppression pipeline and its storage (US1 feeds it; US1's value is realized through it).
- The existing shared event stream and its log consumer (US3 targets it).
- The existing rspamd integration and its result-review channel (US5 enriches it).
- The existing secret storage (encrypted-at-rest) and per-node key materialization (US1 and US4 secrets;
  FR-054 constraint).
- The existing clustered data store used for shared state (US2 cluster-wide limits, US3 stream).
- The live end-to-end mail and cluster test harnesses (validation of all stories).

## Out of Scope

- **Embedding DKIM (or any) private keys inline in the generated policy.** Explicitly rejected: the policy
  is published cluster-wide, so inline plaintext keys would place private key material in the shared
  snapshot, on every node's disk in cleartext, and in inter-node payloads — forbidden by the
  secrets-encrypted-at-rest principle. Keys stay encrypted at rest and materialized to a local restricted
  key file per node, which already guarantees every node has the key (FR-054).
- Changing the mail engine's (KumoMTA's) own internals.
- The already-shipped suppression gate, per-route queue visibility, and live queue control (foundation,
  not reopened here).
- Soft/transient-bounce suppression policy changes (only hard bounces suppress; existing retry behavior
  unchanged).
- A new log ingestion path or event schema (US3 reuses the existing stream and record shape).
