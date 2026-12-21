# Feature Specification: iris-rs — KumoMTA Administration & Control Plane (Rust remake)

**Feature Branch**: `001-kumomta-control-plane`

**Created**: 2026-12-02

**Status**: Draft

**Input**: User description: Rust rewrite of the Go project `menta2k/iris` — a KumoMTA administration UI and control plane — with exact functional parity. Frontend rebuilt fresh in Vue 3 + TypeScript; backend exposes a clean HTTP/JSON REST API (no native gRPC); policy-engine rendering approach decided at planning time.

## Overview

iris-rs is an **administration UI and control plane for KumoMTA** (a high-performance, Lua-configured Message Transfer Agent). iris-rs does **not** relay mail itself. It does two things:

1. **Configure (iris-rs → KumoMTA).** Operators manage sending configuration, deliverability policy, inbound routing, and safety settings through a web UI / REST API. iris-rs stores this desired state, compiles it into a complete KumoMTA policy, writes that policy to `kumod`, and reloads or restarts the MTA so the change takes effect.
2. **Observe (KumoMTA → iris-rs).** The generated policy streams KumoMTA's structured log records onto a message bus. iris-rs background workers consume those records and persist them into time-series storage, powering the Mail Logs, Bounces, Feedback, DMARC, and Dashboard views.

The remake MUST preserve every user-facing feature and behavior of the original iris (per the project constitution, Principle I), while adopting an idiomatic, safe, well-tested Rust backend, a freshly rebuilt Vue 3 + TypeScript frontend, and a clean REST API.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Authenticate and administer access (Priority: P1)

An operator signs in with email + password, completes TOTP MFA, and receives a session. An owner/security admin manages users, assigns roles, and reviews the audit log. Every protected action is gated by fine-grained, server-enforced permissions.

**Why this priority**: Nothing else in the product is reachable without authentication, sessions, and RBAC. This is the security spine and the minimum viable slice that makes the system usable and safe.

**Independent Test**: Bootstrap the first owner from environment variables on an empty database, log in, complete MFA, call an authorized endpoint (success) and an unauthorized one (403), and confirm the login and privileged actions appear in the audit log.

**Acceptance Scenarios**:

1. **Given** an empty user table and bootstrap env vars set, **When** the process starts, **Then** a single owner account is seeded and can log in.
2. **Given** a user with MFA required, **When** they submit correct credentials, **Then** they are prompted for a TOTP code and only receive a full session after a valid code.
3. **Given** a signed session, **When** the operator calls an endpoint their roles do not permit, **Then** the request is rejected with a permission-denied error and no state changes.
4. **Given** an owner, **When** they create a user, assign roles, disable a user, or reset a password, **Then** the change takes effect and is recorded in the audit log.
5. **Given** an invalid or expired/ tampered session token, **When** any protected endpoint is called, **Then** access is denied.

---

### User Story 2 - Configure sending and apply it to KumoMTA (Priority: P1)

An operator defines listeners, egress sources (VMTAs), weighted egress pools (VMTA groups), and routing rules, previews the generated KumoMTA policy with a checksum and lint result, and applies it. iris-rs writes the policy and reloads or restarts `kumod` as appropriate.

**Why this priority**: Configuring KumoMTA and pushing that configuration live is the core reason the control plane exists. Combined with Story 1 this is the MVP: a user can securely configure an MTA and make it take effect.

**Independent Test**: With a KumoMTA stub, create a listener, VMTA, group, and routing rule; generate the policy (deterministic bytes, passes lint); apply it; and confirm the applied config, checksum, and whether a restart was required are reported and audited. Verify that an init-block change (e.g. a listener) is detected as requiring a restart.

**Acceptance Scenarios**:

1. **Given** configured sending entities, **When** the operator requests the generated config, **Then** a preview, a checksum, and lint results are returned, and the same configuration always produces identical bytes.
2. **Given** a generated config that fails lint/validation, **When** previewed or applied, **Then** it is flagged and NOT written to the MTA.
3. **Given** a valid config and the `service:control` permission plus confirmation, **When** the operator applies it, **Then** iris-rs writes the policy and reloads `kumod`, and the result reports checksum, summary, and whether a restart was needed.
4. **Given** a change inside the MTA init block (listeners, spool, log hook), **When** applied, **Then** iris-rs detects a restart is required and either restarts (if a restart hook is configured) or falls back to reload and flags that a manual restart is required.
5. **Given** any apply, **When** it completes, **Then** it is recorded in the audit log.

---

### User Story 3 - Observe mail flow from KumoMTA logs (Priority: P1)

Operators watch deliveries, bounces, complaints, and DMARC reports flow in from KumoMTA. Background workers ingest the MTA's structured logs from the message bus and persist them; the UI shows live mail logs and per-record detail, including the next delivery attempt for queued mail.

**Why this priority**: Observation is the other half of a control plane; without it operators are configuring blind. It is required for the product to deliver its promised value.

**Independent Test**: Feed structured log records onto the bus; confirm workers persist them as mail records; verify the Mail Logs view lists and filters them, shows record detail, and reports the next delivery attempt; confirm a hard bounce triggers auto-suppression per settings.

**Acceptance Scenarios**:

1. **Given** KumoMTA log records on the bus, **When** the log-stream worker runs, **Then** each record is persisted and visible in Mail Logs with filtering and pagination.
2. **Given** a queued message, **When** an operator opens its record, **Then** the next scheduled delivery attempt is shown.
3. **Given** a hard bounce and auto-suppression enabled, **When** ingested, **Then** the recipient is added to the suppression list.
4. **Given** a worker panics, **When** it fails, **Then** it is restarted (supervised) and the failure is recorded in the worker-error log.

---

### User Story 4 - Protect deliverability (DKIM, suppression, TLS, bounces, feedback, DMARC) (Priority: P2)

Operators manage DKIM signing keys, a suppression list with TTLs, per-domain outbound TLS policy, async bounce (DSN) handling with VERP and classification, feedback-loop (ARF) complaint ingestion with provenance verification, and DMARC aggregate-report parsing.

**Why this priority**: Deliverability is the product's domain value beyond basic sending, but it builds on Stories 1–3 (config + observation). It is a large, cohesive slice that can ship after the core.

**Independent Test**: Generate a DKIM key and confirm the policy signs for that domain; add/remove suppression entries and confirm TTL expiry and SMTP-time consultation; set a require-TLS / relax / disable policy per domain and confirm it is reflected in egress; feed a DSN, an ARF report, and a DMARC aggregate report and confirm each is captured, parsed, classified, and (where applicable) drives suppression.

**Acceptance Scenarios**:

1. **Given** a DKIM domain with a generated key, **When** config is applied, **Then** outbound mail for that domain is signed.
2. **Given** a suppression entry with a TTL, **When** the TTL elapses, **Then** the entry expires and no longer blocks sending; while present, suppressed recipients are rejected at SMTP time.
3. **Given** a per-domain TLS policy of require/relax/disable, **When** sending to that domain, **Then** the configured TLS behavior is enforced.
4. **Given** an inbound DSN at the bounce domain, **When** processed, **Then** it is VERP-decoded, classified, linked to the original recipient, and may auto-suppress per thresholds/rules.
5. **Given** an ARF complaint, **When** `fbl_require_verification` is on, **Then** auto-suppression occurs only when provenance is verified.
6. **Given** a DMARC aggregate report (including zip/gzip attachments) at the report address, **When** processed, **Then** it is parsed into reports/records and shown with stats by domain.

---

### User Story 5 - Route inbound mail and scan for spam (Priority: P2)

Operators define inbound routes for domains they host — deliver to a maildir, forward to a smarthost, or POST to a webhook — with optional per-route rspamd scanning, and review rspamd results.

**Why this priority**: Inbound routing is a distinct, self-contained capability layered on the reception pipeline; valuable but not required for the outbound MVP.

**Independent Test**: Create a maildir, a forward, and a webhook route; send mail for each hosted domain through the (stubbed) reception pipeline; confirm correct dispatch, that an rspamd scan runs when enabled, and that verdicts appear in the Rspamd Results view.

**Acceptance Scenarios**:

1. **Given** a maildir route, **When** mail arrives for its domain, **Then** it is delivered to the configured maildir.
2. **Given** a forward route, **When** mail arrives, **Then** it is relayed to the smarthost.
3. **Given** a webhook route, **When** mail arrives, **Then** the configured webhook is invoked.
4. **Given** rspamd scanning enabled on a route (tag/enforce), **When** mail arrives, **Then** it is scanned and the verdict is recorded; in enforce mode spam is acted upon.

---

### User Story 6 - Monitor inbox placement (ESP monitoring) (Priority: P3)

Operators register seed mailbox accounts (IMAP/POP3), send probe messages, and see whether probes land in inbox vs spam across providers, with per-probe events, the raw message, and optional LLM-based header spam-risk analysis.

**Why this priority**: A valuable deliverability-intelligence feature, but independent of the core and the heaviest external-integration surface (IMAP/POP3/LLM).

**Independent Test**: Add a seed mailbox (password stored encrypted), verify the account connects, send a probe, let the fetch worker reconcile placement, and confirm placement/events/raw message are shown; with an LLM key configured, confirm header spam analysis is produced.

**Acceptance Scenarios**:

1. **Given** a seed mailbox with credentials, **When** the operator verifies the account, **Then** connectivity is confirmed and the stored password is never returned in plaintext.
2. **Given** a sent probe, **When** the fetch/reconcile workers run, **Then** inbox-vs-spam placement is determined and probe events are recorded.
3. **Given** a probe, **When** an operator opens it, **Then** the raw message and (if LLM configured) a header spam-risk analysis are available.

---

### User Story 7 - Operate, diagnose, and maintain (dashboard, queues, ACME, retention, tools) (Priority: P3)

Operators view a Prometheus-backed dashboard, inspect and control KumoMTA queues (suspend/resume/bounce), manage ACME/Let's Encrypt certificates (issuance + auto-renewal, DNS-01 providers and HTTP-01 challenge), configure retention (per-table compression/drop + manual run), and run diagnostics (sender diagnose, RBL/DNSBL check). System monitor, event processors, subject classifications, and global settings round out configuration.

**Why this priority**: Operational tooling that enhances day-2 operations; layered on top of the core and independently demonstrable.

**Independent Test**: With Prometheus (or stub) configured, render the dashboard tiles and time-series; issue a queue suspend/resume/bounce command and confirm it is executed by the service-control worker and audited; request and renew a certificate; configure a retention policy and run it manually; run a diagnose and an RBL check and see results.

**Acceptance Scenarios**:

1. **Given** metrics available, **When** the dashboard loads, **Then** summary tiles, mail-volume/flow, queue health, service status, system and warmup stats, and recent activity are shown.
2. **Given** a running queue, **When** an operator issues suspend/resume/bounce, **Then** the command is queued, executed against `kumod`, and audited.
3. **Given** an ACME account and a domain, **When** a certificate is requested, **Then** it is issued (via HTTP-01 or a configured DNS-01 provider), mirrored to the cert directory, and auto-renewed before expiry.
4. **Given** a retention policy, **When** run (scheduled or manual), **Then** the configured table's old chunks are compressed/dropped and disk is reclaimed.
5. **Given** a sender/domain, **When** an operator runs diagnose or an RBL check, **Then** MX/SPF/DKIM and blocklist results are returned.

---

### User Story 8 - Accept injected mail via the GreenArrow-compatible API (Priority: P3)

External systems submit mail to iris-rs's GreenArrow-compatible injection listener using managed injection credentials; iris-rs authenticates the credential and hands the message to the sending pipeline.

**Why this priority**: A compatibility/integration surface preserved from the original; independent of the UI-driven flows.

**Independent Test**: Create an injection credential, set its password (stored encrypted), submit a message to the injection endpoint with that credential, and confirm acceptance and that an invalid credential is rejected.

**Acceptance Scenarios**:

1. **Given** a valid injection credential, **When** a message is injected, **Then** it is accepted and enters the sending pipeline.
2. **Given** an invalid/disabled credential, **When** injection is attempted, **Then** it is rejected.
3. **Given** a credential, **When** its password is set, **Then** the password is stored encrypted and never returned.

### Edge Cases

- **No live MTA/scanner**: With stub mode enabled, config "applies" to an in-memory stub and rspamd scanning is stubbed, so the system runs fully without KumoMTA or rspamd present.
- **Restart hook missing**: An init-block change requires a restart but no restart hook is configured → fall back to reload and clearly flag that a manual restart is required (changes otherwise silently do not take effect).
- **Invalid policy**: Generated policy fails lint/validation → flagged, never written.
- **Secret handling**: Missing encryption key when storing mailbox/injection credentials → storing credentials is refused with a clear error; secrets are never logged or returned.
- **Session secret absent**: Signing secret not provided and dev-bypass off → startup fails fast rather than running insecure.
- **Suppression at SMTP time**: Suppression list must be consultable at reception time even under MTA load; the durable store and the fast cache must not diverge destructively (cache is authoritative for SMTP-time checks, DB mirrors).
- **Worker failure**: A stream consumer panics → supervised restart; repeated failures recorded in the worker-error log without crashing the process.
- **Large/compressed DMARC**: Aggregate reports arriving as zip/gzip attachments must be decompressed and parsed.
- **Duplicate/replayed stream records**: Consumer groups must not double-count or lose records on redelivery.
- **Config drift**: The live applied policy differs from the current desired state → the UI surfaces drift and offers re-apply.
- **Deterministic ordering**: Entities rendered into the policy in a stable order so checksums are reproducible regardless of insertion order.

## Requirements *(mandatory)*

### Functional Requirements

#### Authentication, sessions & MFA
- **FR-001**: System MUST authenticate users by email + password and issue a signed, stateless session valid for a configurable TTL.
- **FR-002**: System MUST support TOTP-based MFA: when MFA is required, a session is only fully granted after a valid TOTP code; users MUST be able to enroll, confirm, and disable MFA.
- **FR-003**: System MUST provide current-user lookup, password change, and logout.
- **FR-004**: System MUST seed the first owner account from environment configuration when the user table is empty, and MUST NOT do so otherwise.
- **FR-005**: System MUST reject tampered, expired, or invalid session tokens; a development bypass MAY disable auth entirely but only via explicit configuration intended for local use.

#### Authorization (RBAC) & users
- **FR-006**: System MUST enforce fine-grained permissions server-side before every protected operation; UI hiding is presentation only.
- **FR-007**: System MUST provide the original permission set and a wildcard permission reserved for the owner. The **canonical permission vocabulary is the original backend's fine-grained set** — `vmta:read/write`, `routing:read/write`, `mail:read`, `queue:read`, `queue:control`, `service:control`, `worker-logs:read`, `dkim:read/write`, `suppression:read/write`, `webhook:read/write` (gates inbound routes), `rspamd:read`, `user:read/write`, `audit:read`, `dashboard:read`, `settings:read/write`, `injection:read/write`, `monitoring:read/write`, and `*` (owner). This set is authoritative wherever the original's frontend navigation used coarser labels (e.g. `outbound:read`, `operations:read/write`, `domain-safety:read`, `inbound:read`, `security:read/write`); the UI MUST map nav-group visibility onto these canonical permissions rather than introducing a second vocabulary.
- **FR-008**: System MUST seed the built-in roles `owner`, `operator`, `security_admin`, and `viewer` with their original grants, and MUST allow custom roles with any subset of permissions.
- **FR-009**: System MUST support user CRUD, enable/disable, role assignment (effective permissions = union of roles), and password reset.

#### Audit
- **FR-010**: System MUST record privileged and state-changing actions (config apply, user/role changes, credential changes, queue/service control, and other sensitive operations) to an audit log that is listable and filterable.

#### Outbound configuration
- **FR-011**: System MUST manage Listeners (inbound MX and submission) including the relay allowlist model and a listener role.
- **FR-012**: System MUST manage VMTAs (egress source: IP address, EHLO identity, TLS mode, egress identity).
- **FR-013**: System MUST manage VMTA Groups as weighted egress pools.
- **FR-014**: System MUST manage Routing Rules that classify mail into a mailclass and pin egress by match conditions (mailclass header, recipient, sender IP, and header match).
- **FR-015**: System MUST manage IP Warmup schedules (warmup curves, create/update, pause/resume) and report warmup delivery stats.
- **FR-016**: System MUST manage Delivery Blueprints (create/update, set status, seed built-in blueprints).
- **FR-017**: System MUST manage Shaping Automation (Traffic-Shaping Automation) rules with enable/disable status.

#### Policy generation & apply
- **FR-018**: System MUST compile the active configuration snapshot into a complete KumoMTA policy deterministically (identical snapshot → identical output).
- **FR-019**: System MUST lint/validate generated policy and flag (never apply) an invalid policy; it MUST expose a read-only preview with a checksum.
- **FR-020**: System MUST apply policy by writing it to the configured path and reloading `kumod`, gated by `service:control` and explicit confirmation, and MUST record the applied config, checksum, summary, and status.
- **FR-021**: System MUST detect whether a change requires a reload or a restart (init-block changes need restart), use the configured reload/restart hook accordingly, and when a restart is required but no restart hook exists, fall back to reload and flag that a manual restart is required.
- **FR-022**: System MUST report applied-config and config status (including drift between desired and applied).

#### Observation: logs, bounces, feedback, DMARC
- **FR-023**: System MUST ingest KumoMTA structured log records from the message bus into persistent mail records, supporting listing, filtering, pagination, record detail, and next-delivery-attempt lookup.
- **FR-024**: System MUST capture and process async bounces (DSNs) at the bounce domain: VERP decode, classification, DSN message capture, and auto-suppression per configurable thresholds and bounce rules/actions.
- **FR-025**: System MUST manage Bounce Rules (CRUD, reset to defaults, min-attempts/suppress-TTL options) and Bounce Actions, and support testing a bounce diagnostic.
- **FR-026**: System MUST ingest feedback-loop (ARF) complaints with provenance verification, gated auto-suppression (`fbl_require_verification`), and FBL endpoint/domain management.
- **FR-027**: System MUST capture and parse DMARC aggregate reports (including zip/gzip attachments) and expose DMARC stats, reports, and domains.

#### Deliverability & domain safety
- **FR-028**: System MUST manage DKIM domains and generate DKIM keys; applied policy MUST sign outbound mail for configured domains.
- **FR-029**: System MUST provide a suppression list backed by a fast store with per-entry TTL and per-mailclass scoping, consultable at SMTP time, with a durable mirror; and expose suppression-related DSN messages.
- **FR-030**: System MUST manage per-domain outbound TLS policy with require / relax / disable modes (for broken-cert receivers).
- **FR-031**: System MUST provide a Domain Bounce Readiness check (MX/SPF/DKIM) for sending domains.

#### Inbound
- **FR-032**: System MUST manage Inbound Routes with maildir, forward-smarthost, and webhook destinations, and per-route optional rspamd scanning.
- **FR-033**: System MUST scan inbound mail with rspamd when enabled (off/tag/enforce modes) and expose rspamd results.

#### Inbox / ESP monitoring
- **FR-034**: System MUST manage seed mailbox accounts (IMAP/POP3) with encrypted-at-rest passwords, account verification, probe sending, placement determination (inbox vs spam), probe listing, probe events, and raw-message retrieval.
- **FR-035**: System MAY use an LLM (when configured) for inbox-monitoring header spam-risk analysis and for subject classification; absence of an LLM MUST degrade gracefully.

#### Configuration knobs
- **FR-036**: System MUST provide singleton Global Settings (deployment-level policy knobs) that take precedence over process-config defaults at render time.
- **FR-037**: System MUST manage Subject Classifications (match rules, optional LLM), Event Processors (CRUD, test, drivers: redis/webhook/greenarrow), System Monitor (settings + test notification), and Retention policies (per-table compression/drop + manual run).

#### Operations & tooling
- **FR-038**: System MUST provide a dashboard with summary tiles and Prometheus-backed time-series (mail volume/flow, queue health, service status, system metrics, warmup stats, queue-time histogram, mailclass and recipient-domain stats) and recent mail/audit activity.
- **FR-039**: System MUST list KumoMTA queues and request queue actions (suspend/resume/bounce) executed asynchronously by a service-control worker.
- **FR-040**: System MUST provide a generic worker-error log for background workers.
- **FR-041**: System MUST provide service control (reload/restart) requests, serialized and audited.
- **FR-042**: System MUST manage ACME/Let's Encrypt: account, certificate issuance/renewal/deletion, DNS-01 providers, and an HTTP-01 challenge responder; certificates MUST be mirrored to the configured directory and auto-renewed before expiry.
- **FR-043**: System MUST provide Diagnose (sender diagnostics) and RBL/DNSBL check tools.

#### Injection API
- **FR-044**: System MUST provide a GreenArrow-compatible mail injection listener authenticated by managed injection credentials (CRUD + set-password, passwords encrypted at rest).

#### Cross-cutting
- **FR-045**: System MUST run background workers (log-stream, dsn, dmarc, rspamd-ingest, service-control, acme-challenge, acme-renewer, retention, sysmon, warmup, classification, monitoring, errlog-flush) as supervised tasks that restart on failure without crashing the process.
- **FR-046**: System MUST encrypt stored secrets (mailbox passwords, injection credentials, session signing material, external API keys) at rest and MUST NOT log or return them in API responses.
- **FR-047**: System MUST support stub modes for KumoMTA and rspamd so the backend runs with no live MTA or scanner.
- **FR-048**: System MUST read process configuration from a YAML file with environment-variable overrides for secrets/connections, apply embedded database migrations on startup when configured, and validate required secrets at startup.
- **FR-049**: System MUST expose a clean HTTP/JSON REST API covering all of the above, with request validation at the boundary, consistent error semantics (including permission-denied), and a machine-readable contract (OpenAPI) that the frontend consumes.
- **FR-050**: System MUST provide a live event/stream mechanism to the UI for real-time views (e.g. live mail logs), equivalent to the original's realtime updates.
- **FR-051**: The frontend MUST reproduce the original's full navigation and page set (Dashboard; Sending; Monitoring/Operations; Configuration; Deliverability; Inbound; Tools; Access) and hide controls the user lacks permission for (presentation only). Nav-group and page visibility MUST be derived from the canonical permission vocabulary defined in FR-007 (a single source of truth shared with the server-side RBAC checks), not from a separate frontend-only permission naming.

### Key Entities *(include if feature involves data)*

- **User**: An operator account — email, password credential, enabled/disabled, assigned roles, MFA secret/status.
- **Role / Permission**: A named set of fine-grained permissions; roles assigned to users; wildcard for owner.
- **Session**: A signed, stateless, time-limited proof of authentication (and MFA completion).
- **Audit Entry**: A record of a privileged action — actor, action, target, timestamp, context.
- **Listener**: An inbound MX or submission endpoint with relay allowlist and role.
- **VMTA**: An egress source — IP, EHLO identity, TLS mode.
- **VMTA Group**: A weighted pool of VMTAs.
- **Routing Rule**: A match (mailclass header / recipient / sender IP / header conditions) → mailclass + egress pinning, with priority.
- **Warmup Schedule / Curve**: A per-IP ramp plan with status and delivery stats.
- **Delivery Blueprint / Shaping Automation Rule**: Traffic-shaping configuration with status.
- **DKIM Domain / Key**: A signing domain and its key material.
- **Suppression Entry**: A suppressed recipient/domain with TTL and mailclass scope; durable + cached.
- **TLS Policy**: Per-domain outbound TLS mode (require/relax/disable).
- **Bounce / DSN Message / Bounce Rule / Bounce Action**: Async bounce capture, classification, and response policy.
- **Feedback Report (ARF) / Feedback Loop / FBL Domain**: Complaint ingestion with provenance verification.
- **DMARC Report / Record / Domain**: Parsed aggregate-report data and stats.
- **Inbound Route**: A hosted-domain route (maildir/forward/webhook) with optional rspamd scanning.
- **Rspamd Result**: A spam verdict for an inbound message.
- **Monitoring Account / Probe / Probe Event / Probe Raw**: Seed mailbox, probe, placement events, raw message.
- **Mail Record**: An ingested KumoMTA log record (delivery/bounce/etc.) with classification and egress source.
- **Queue / Queue Action / Service Control Request**: KumoMTA scheduled-queue view and control commands.
- **Worker Error**: A background-worker error log entry.
- **ACME Account / Certificate / DNS Provider**: Certificate lifecycle state.
- **Global Settings**: The singleton deployment-level policy knobs.
- **Subject Classification / Event Processor / Retention Policy / System Monitor Settings**: Configuration-domain entities.
- **Injection Credential**: A GreenArrow-compatible injection auth credential with encrypted password.
- **Config Snapshot / Generated Config / Applied Config**: The rendered policy, its checksum, and its applied state.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: An operator can go from a fresh database to a live, applied KumoMTA configuration (bootstrap → login → MFA → configure listener/VMTA/group/route → preview → apply) without leaving the UI.
- **SC-002**: 100% of the original iris user-facing capabilities (every navigation item and every original operation) are present in iris-rs or explicitly recorded as an approved omission.
- **SC-003**: Generating the policy for an unchanged configuration twice produces byte-identical output and the same checksum, 100% of the time.
- **SC-004**: Every protected operation denies access when the caller lacks the required permission (0 unauthorized state changes across the authorization test suite).
- **SC-005**: An invalid generated policy is never written to the MTA (0 invalid applies); init-block changes are correctly identified as requiring a restart in 100% of test cases.
- **SC-006**: Ingested KumoMTA log records appear in Mail Logs and a hard bounce results in a suppression entry within the system's processing window; no records are lost or double-counted on consumer-group redelivery in tests.
- **SC-007**: Stored secrets never appear in API responses or logs (verified across the test suite), and the system refuses to store credentials when no encryption key is configured.
- **SC-008**: The system runs end-to-end in stub mode with no live KumoMTA or rspamd, enabling full local development and automated testing.
- **SC-009**: Background workers survive induced panics (supervised restart) without crashing the process, and failures are captured in the worker-error log.
- **SC-010**: Backend crates meet the constitution's ≥80% coverage gate, with unit, integration, and contract/e2e layers present for each feature domain.

## Assumptions

- **Parity baseline**: The authoritative requirements baseline is the behavior of the original `menta2k/iris` at its current `main`, as described by its `docs/` and `backend/api` surface. Where the original is ambiguous, industry-standard behavior is assumed and recorded in the plan.
- **Frontend**: Rebuilt fresh in Vue 3 + TypeScript against the new REST API; it reproduces the original navigation and pages but is not required to be visually identical to the original.
- **API shape**: A clean HTTP/JSON REST API; routes/payloads are redesigned and are NOT required to be byte-compatible with the original gRPC/HTTP gateway. No native gRPC server is provided. An OpenAPI contract is the source of truth for the frontend client.
- **Policy-engine approach**: Whether to render Lua from a typed model via a template engine, or ship a fixed Lua policy that reads iris-rs config/data at runtime, is deferred to the plan's research phase; either way output/behavior MUST satisfy FR-018–FR-022 (deterministic, lint-gated, reload/restart-aware).
- **Storage**: PostgreSQL/TimescaleDB for configuration tables, event hypertables, and continuous aggregates; Redis for the event bus, in-process command queues, and the suppression cache. Data model is equivalent to the original but MAY be restructured.
- **External integrations**: KumoMTA (`kumod`), rspamd, Prometheus, ACME/Let's Encrypt, IMAP/POP3, and an optional LLM are integrated as in the original; all have stub/absent fallbacks where the original provided them.
- **⚠️ Verify the latest KumoMTA documentation before implementing**: KumoMTA's Lua policy API (callbacks such as `kumo.on('init')`, `get_listener_domain`, `smtp_server_message_received`, `get_queue_config`, `get_egress_pool`, `get_egress_path_config`), its admin/HTTP API, and its reload-vs-restart semantics evolve between releases. Before building the policy engine (`iris-policy`) and the `kumod` adapter (`iris-mta`), confirm the current callback signatures, config-epoch/reload mechanism, bounce-classifier format, and log-hook shape against the official KumoMTA docs (docs.kumomta.com) for the target `kumod` version, and record the pinned version. The original iris code is the behavioral reference, but the live KumoMTA contract is authoritative where the two differ.
- **Deployment**: Equivalent deployment artifacts to the original (container images, Docker Compose for dev storage, and a Debian/RPM systemd package) are in scope but are detailed at planning time.
- **Migration of existing data** from a running original iris deployment is out of scope unless later requested.

## Out of Scope

- Replacing or modifying KumoMTA itself (iris-rs configures and observes it; it does not relay mail).
- Byte-for-byte API wire compatibility with the original gRPC/HTTP gateway.
- A pixel-perfect visual clone of the original Vue UI.
- Live data migration tooling from an existing original-iris database (unless requested later).
