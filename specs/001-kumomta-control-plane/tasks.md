---

description: "Task list for iris-rs — KumoMTA Administration & Control Plane"
---

# Tasks: iris-rs — KumoMTA Administration & Control Plane

**Input**: Design documents from `/specs/001-kumomta-control-plane/`
**Prerequisites**: plan.md, spec.md, research.md, data-model.md, contracts/openapi.yaml, quickstart.md

**Tests**: TDD is NON-NEGOTIABLE (constitution Principle III). Contract/integration tests are authored and
confirmed failing before the implementation that satisfies them, in every user story phase.

**Organization**: Setup → Foundational (blocking) → one phase per user story (priority order) → Polish.
`[P]` = parallelizable (different files, no incomplete dependency). Story labels `[US1]`…`[US8]` on
story tasks only. Paths assume the workspace layout in plan.md (`crates/…`, `bin/iris`, `frontend/`,
`deploy/`).

---

## Phase 1: Setup

- [X] T001 Create the Cargo workspace root `Cargo.toml` (workspace members for all crates) and `rust-toolchain.toml` pinning the stable MSRV
- [X] T002 [P] Create empty crate skeletons with `Cargo.toml` + `src/lib.rs`: `crates/iris-core`, `iris-config`, `iris-secrets`, `iris-db`, `iris-redis`, `iris-policy`, `iris-mta`, `iris-rspamd`, `iris-acme`, `iris-monitoring`, `iris-llm`, `iris-auth`, `iris-api`, `iris-workers`, `iris-testkit`, and `bin/iris`
- [X] T003 [P] Add shared workspace dependencies + lints to the root manifest (tokio, axum, tower-http, sqlx, redis, serde, tracing, thiserror, validator/garde, argon2, totp-rs, jsonwebtoken/rusty_paseto, aes-gcm, minijinja, full_moon/mlua, instant-acme, async-imap, reqwest, utoipa, chrono/time); enable `#![deny(warnings)]`-equivalent clippy config
- [X] T004 [P] Add `configs/iris.example.yaml` mirroring the process-config schema (server/data/redis/auth/kumomta/rspamd/log) from research + quickstart
- [X] T005 [P] Set up CI: `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test --workspace`, `cargo llvm-cov --fail-under-lines 80`; and frontend lint/test jobs
- [X] T006 [P] Scaffold the Vue 3 + TypeScript frontend under `frontend/` (Vite, Vue Router, Pinia, Vitest, Playwright) with an `pnpm gen:api` script that generates the TS client from `contracts/openapi.yaml`
- [X] T007 [P] Add `deploy/compose/docker-compose.yml` providing TimescaleDB + Redis for local dev (per quickstart)

**Checkpoint**: `cargo build --workspace` and `pnpm install` succeed on empty skeletons.

---

## Phase 2: Foundational (BLOCKING — must complete before any user story)

**Purpose**: shared types, storage, transport, security, and worker plumbing every story depends on.

### iris-core (domain types, permissions, errors)
- [X] T008 [P] Define `DomainError` (typed enum via thiserror) + HTTP-status/code mapping (incl. `PERMISSION_DENIED`, `VALIDATION`, `NOT_FOUND`, `CONFLICT`) in `crates/iris-core/src/error.rs`
- [X] T009 [P] Define `Permission`, `PermissionSet` (wildcard `*` honored), built-in roles (`owner`/`operator`/`security_admin`/`viewer`) and their grants in `crates/iris-core/src/permission.rs` — this enum is the single canonical permission vocabulary (spec FR-007) that both the RBAC middleware and the frontend nav visibility consume; do NOT introduce a second coarse nav-only vocabulary (per data-model "permissions")
- [X] T010 [P] Define core domain newtypes + shared value types (ids, email, pagination) and the `ConfigSnapshot` type skeleton in `crates/iris-core/src/{model,snapshot}.rs`
- [X] T011 [P] Declare repository traits (one per domain aggregate) in `crates/iris-core/src/repo.rs` so business logic depends on abstractions
- [X] T012 [P] Unit tests for `PermissionSet::has/authorize` (wildcard + deny) in `crates/iris-core/tests/permission.rs`

### iris-config + iris-secrets
- [X] T013 [P] Implement YAML process-config loading + env overrides (`IRIS_*`) with fail-fast validation of required secrets in `crates/iris-config/src/lib.rs`
- [X] T014 [P] Implement global-settings resolution (DB singleton overrides process defaults at render time) interface in `crates/iris-config/src/global.rs`
- [X] T015 [P] Implement AES-GCM encrypt/decrypt with key loading (fail-closed when key absent) in `crates/iris-secrets/src/lib.rs`; unit tests for round-trip + refusal-without-key (supports FR-046, SC-007)

### iris-db (migrations harness + base repos)
- [X] T016 Create the sqlx connection pool + embedded-migration runner (apply on start when configured) in `crates/iris-db/src/lib.rs`
- [X] T017 Author migration `0001_core` (users, roles, permissions, user_roles, role_permissions, audit_entries hypertable, config_state, worker_error_logs) in `crates/iris-db/migrations/` — `worker_error_logs` lives here (not US3) because the foundational supervisor (T030) writes to it
- [X] T018 [P] Provide the `iris-testkit` Postgres+Redis fixture (ephemeral DB per test, migrations applied, stub wiring, data factories) in `crates/iris-testkit/src/lib.rs`

### iris-redis (streams + cache)
- [X] T019 [P] Implement the Redis Streams consumer-group reader (XREADGROUP/XACK/XAUTOCLAIM reclaim, per-process consumer name) + producer in `crates/iris-redis/src/streams.rs`
- [X] T020 [P] Implement the write-through suppression cache (per-entry TTL) + in-process command-queue helpers in `crates/iris-redis/src/{cache,commands}.rs`
- [X] T021 [P] Integration test (testkit): stream round-trip with redelivery → no loss, no double-ack (supports SC-006)

### iris-mta + iris-rspamd (adapters + stubs)
- [X] T022 [P] Define the `MtaAdapter` trait (ApplyConfig(content, restart) → path/summary; reload/restart hook invocation) + in-memory stub recording applied content/checksum in `crates/iris-mta/src/{lib,stub,http}.rs`
- [X] T023 [P] Define the `RspamdClient` trait + HTTP impl + benign-verdict stub in `crates/iris-rspamd/src/lib.rs`

### iris-auth
- [X] T024 [P] Implement argon2id password hashing/verify, TOTP (enroll/confirm/verify), and signed-session issue/verify (PASETO/JWT, TTL) in `crates/iris-auth/src/{password,totp,session}.rs`; unit tests for each

### iris-api (axum skeleton, OpenAPI, RBAC, errors, SSE)
- [X] T025 Create the axum app skeleton (router, state, tower-http tracing/timeouts) + `DomainError`→HTTP responder + response envelope in `crates/iris-api/src/{app,error,envelope}.rs`
- [X] T026 Implement the session extractor + RBAC middleware (loads session, enforces per-route `Permission`, returns 403 `PERMISSION_DENIED`) in `crates/iris-api/src/middleware/auth.rs`; honor `auth.dev_bypass` (local-dev only) to short-circuit auth, defaulting OFF (supports FR-005)
- [X] T026b [P] Unit/integration test: with `auth.dev_bypass` unset, protected routes require a valid session (401/403); with it explicitly enabled, auth is bypassed — assert OFF is the default — in `crates/iris-api/tests/dev_bypass.rs` (supports FR-005)
- [X] T027 [P] Wire utoipa OpenAPI generation serving `/openapi.json` consistent with `contracts/openapi.yaml`; add a contract test asserting generated paths cover the contract's path set
- [X] T028 [P] Implement the SSE endpoint `/events/stream` scaffold (topic fan-out) in `crates/iris-api/src/sse.rs` (supports FR-050)
- [X] T029 [P] Implement the audit-write helper + middleware hook (records actor/action/target/status) in `crates/iris-api/src/audit.rs` (supports FR-010, FR-049)

### iris-workers (supervisor)
- [X] T030 Implement the worker supervisor (spawn each worker as a restart-on-panic Tokio task with backoff; failures → worker_error_logs) + registry in `crates/iris-workers/src/supervisor.rs` (supports FR-045, SC-009)
- [X] T030b [P] Integration test (testkit): register a worker with a test-only panic hook → induce a panic → assert the process survives, the worker is restarted with backoff, and a failure entry is written to `worker_error_logs`, in `crates/iris-workers/tests/supervisor.rs` (supports FR-045, SC-009)
- [X] T031 Wire `bin/iris/src/main.rs`: load config → run migrations → build secrets/db/redis/mta/rspamd → construct api router → start supervisor → serve HTTP (stub mode default)

**Checkpoint**: server boots in stub mode, `/openapi.json` served, migrations apply, supervisor runs with zero workers; foundational tests green.

---

## Phase 3: User Story 1 — Authenticate & administer access (P1) 🎯 MVP

**Goal**: secure login + TOTP MFA + signed sessions + server-side RBAC + user/role admin + audit.
**Independent test**: bootstrap owner on empty DB → login → MFA → authorized call OK / unauthorized 403; user/role changes audited (quickstart SC-001/SC-004).

- [X] T032 [P] [US1] Contract tests for `/auth/*` (login, mfa verify, me, password, logout, mfa enroll/confirm/disable) in `crates/iris-api/tests/contract/auth.rs` — assert shapes from `contracts/openapi.yaml`, expect fail
- [X] T033 [P] [US1] Contract tests for `/users`, `/users/{id}`, `/users/{id}/password`, `/roles`, `/audit` in `crates/iris-api/tests/contract/users.rs` — expect fail
- [X] T034 [P] [US1] Integration test: bootstrap owner only when users table empty; never otherwise (`crates/iris-db/tests/bootstrap.rs`) — expect fail (per data-model "users" transitions)
- [X] T035 [US1] Implement user/role sqlx repositories in `crates/iris-db/src/repo/{user,role,audit}.rs` honoring `users.email` unique, `users.password_hash`, `users.mfa_secret` encrypted/nullable (cite data-model.md `users.mfa_secret`, `users.enabled`, `roles.builtin`)
- [X] T036 [US1] Seed built-in roles + their permissions in migration `0002_seed_roles` (per data-model built-ins)
- [X] T037 [US1] Implement the auth use cases (login step1, mfa verify step2, change password, logout, current-user, mfa enroll/confirm/disable) in `crates/iris-auth/src/usecase.rs` enforcing `mfa_required` and last-owner safety
- [X] T038 [US1] Implement bootstrap-owner-on-empty-DB at startup in `bin/iris` (reads `IRIS_BOOTSTRAP_ADMIN_*`)
- [X] T039 [US1] Implement `/auth/*` handlers in `crates/iris-api/src/handlers/auth.rs` (public routes) → make T032 green
- [X] T040 [US1] Implement user/role/audit handlers (`user:*`, `audit:read`) in `crates/iris-api/src/handlers/{users,audit}.rs` → make T033 green; enforce last-owner-cannot-disable
- [X] T041 [US1] Register all US1 routes + required permissions in the router; confirm RBAC 403 path (make relevant parts of T026 asserted)
- [X] T042 [P] [US1] Frontend: login + MFA pages, auth store (token handling), `useAuth` guard in `frontend/src/pages/auth/*` + `frontend/src/stores/auth.ts`
- [X] T043 [P] [US1] Frontend: Users, MFA & Permissions, Audit Log pages in `frontend/src/pages/security/*`; nav hides items the user lacks permission for (presentation only)
- [X] T044 [P] [US1] Frontend component/e2e tests for login→MFA and an unauthorized-nav-hidden case in `frontend/tests/`

**Checkpoint**: US1 independently demonstrable; all US1 tests green; coverage maintained.

---

## Phase 4: User Story 2 — Configure sending & apply to KumoMTA (P1) 🎯 MVP

**Goal**: listeners/VMTAs/groups/routing + warmup/blueprints/automation; deterministic lint-gated policy
generation; preview (checksum) and apply with reload-vs-restart detection; all audited.
**Independent test**: create entities → preview (deterministic, valid) → apply (restart detected for init change) in stub mode; invalid policy never applied (quickstart SC-002/SC-003/SC-005).

- [X] T045 [P] [US2] Contract tests for `/listeners`, `/vmtas`, `/vmta-groups`, `/routing-rules` CRUD in `crates/iris-api/tests/contract/outbound.rs` — expect fail
- [X] T046 [P] [US2] Contract tests for `/warmup-schedules*`, `/warmup/stats`, `/blueprints*`, `/automation-rules*` — expect fail
- [X] T047 [P] [US2] Contract tests for `/kumo-config/{preview,apply,applied,status}` + `/service-control` (incl. `restarted`/`manual_restart_required` fields) — expect fail
- [X] T048 [P] [US2] iris-policy unit tests: determinism (identical snapshot → identical bytes + checksum; reordered equal-priority rules → identical output) and dual checksum (full vs init block) in `crates/iris-policy/tests/determinism.rs` — expect fail (supports SC-003)
- [X] T049 [P] [US2] iris-policy unit tests: Lua lint gate rejects invalid rendered Lua; valid renders pass in `crates/iris-policy/tests/lint.rs` — expect fail (supports SC-005)
- [X] T050 [US2] Author migrations for outbound config tables: listeners, vmtas, vmta_groups(+members), routing_rules, warmup_schedules, delivery_blueprints, automation_rules (cite data-model fields e.g. `vmtas.tls_mode`, `routing_rules.match_conditions`, `warmup_schedules.status`)
- [X] T051 [US2] Implement sqlx repositories for the outbound entities in `crates/iris-db/src/repo/outbound.rs`
- [X] T052 [US2] Implement the `ConfigSnapshot` assembler (reads active config + resolved global settings; stable-sorts every collection) in `crates/iris-policy/src/snapshot.rs` (supports FR-018, SC-003)
- [X] T053 [US2] Implement the minijinja Lua templates + renderer for all callbacks (`init`, `get_listener_domain`, `smtp_server_message_received`, `get_queue_config`, `get_egress_pool`, `get_egress_path_config`) in `crates/iris-policy/src/{render.rs,templates/}` (supports FR-018, research §1/§2)
- [X] T054 [US2] Implement the Lua lint gate (full_moon/mlua load-check) + SHA-256 full + init-block checksums in `crates/iris-policy/src/{lint,checksum}.rs` → make T048/T049 green
- [X] T055 [US2] Implement outbound CRUD use cases + handlers (`vmta:*`, `routing:*`) in `crates/iris-api/src/handlers/outbound.rs`; warmup pause/resume + stats → make T045/T046 green
- [X] T056 [US2] Implement kumo-config use cases: preview (render+lint+checksums), apply (lint gate → write via MtaAdapter → reload/restart by init-checksum diff → fallback+flag when no restart hook → record `config_state` → audit), applied, status(drift + restart-required) in `crates/iris-policy/src/apply.rs` + `crates/iris-api/src/handlers/kumo_config.rs` → make T047 green (supports FR-019..FR-022)
- [X] T057 [US2] Implement `/service-control` request handler enqueuing to the command queue (`service:control`, audited)
- [X] T058 [P] [US2] Frontend: Listeners, VMTAs, VMTA Groups, Routing Rules, IP Warmup, Delivery Blueprints, Shaping Automation pages in `frontend/src/pages/outbound/*`
- [X] T059 [P] [US2] Frontend: KumoMTA Config page (preview with checksum + lint issues, drift banner, apply with confirmation + restart notice) in `frontend/src/pages/operations/KumoConfig.vue`
- [X] T060 [P] [US2] Frontend e2e: create entity → preview → apply (stub) happy path in `frontend/tests/e2e/kumomta-config.spec.ts`

**Checkpoint**: an operator can configure sending and apply it live (stub); invalid never applied; reload/restart correct.

---

## Phase 5: User Story 3 — Observe mail flow from KumoMTA logs (P1) 🎯 MVP

**Goal**: ingest structured logs from Redis → mail_records; Mail Logs view + record detail + next-attempt;
hard-bounce auto-suppression; worker-error log; live SSE.
**Independent test**: push log records (incl. hard bounce) → appear in Mail Logs, no duplicates on redelivery, suppression created (quickstart SC-006); induced worker panic recovers (SC-009).

- [X] T061 [P] [US3] Contract tests for `/mail-records`, `/mail-records/{id}/next-attempt`, `/worker-errors`, and `/events/stream` in `crates/iris-api/tests/contract/observe.rs` — expect fail
- [X] T062 [P] [US3] Integration test: log-stream worker persists records idempotently (dedupe on `mail_records.kumo_id`); hard bounce → suppression entry in `crates/iris-workers/tests/log_stream.rs` — expect fail (cite data-model `mail_records.kumo_id`)
- [X] T063 [US3] Author migrations: `mail_records` hypertable + continuous aggregates, `bounce_records` (cite data-model `mail_records.kumo_id`, `mail_records.occurred_at`, `mail_records.classification`; `worker_error_logs` already created in T017)
- [X] T064 [US3] Implement mail-record + worker-error repositories in `crates/iris-db/src/repo/{mail,worker_error}.rs`
- [X] T065 [US3] Implement the `log-stream` worker (consume `iris.mail.events` → persist → auto-suppress hard bounces per global settings → FBL provenance hook) in `crates/iris-workers/src/log_stream.rs` → make T062 green
- [X] T066 [US3] Implement the `errlog-flush` worker + worker-error sink used by the supervisor in `crates/iris-workers/src/errlog.rs`
- [X] T067 [US3] Implement mail-records + worker-errors handlers (`mail:read`, `worker-logs:read`) incl. next-delivery-attempt lookup (via MtaAdapter/queue) in `crates/iris-api/src/handlers/observe.rs` → make T061 green
- [X] T068 [US3] Publish mail-record events to the SSE topic for live Mail Logs
- [X] T069 [P] [US3] Frontend: Mail Logs page (live stream via SSE, filters, pagination), record detail drawer, Worker Errors page in `frontend/src/pages/operations/*`
- [X] T070 [P] [US3] Frontend unit/e2e for live mail logs render + filter in `frontend/tests/`

**Checkpoint**: configuration (US2) + observation (US3) + access (US1) = full MVP. Tag the MVP release here.

---

## Phase 6: User Story 4 — Protect deliverability (P2)

**Goal**: DKIM, suppression list (Redis+TTL+mailclass), TLS policy, bounce handling (DSN/VERP/classification/rules/actions), feedback loops (ARF + verification), DMARC reports.
**Independent test**: generate DKIM key → policy signs; suppression TTL expiry + SMTP-time check; per-domain TLS mode; DSN/ARF/DMARC capture+parse+suppress (quickstart US4).

- [X] T071 [P] [US4] Contract tests: `/dkim-domains*`, `/suppressions*`, `/tls-policies*`, `/domain-check`, `/bounces`, `/dsn-messages`, `/bounce-rules*`, `/feedback-reports`, `/feedback-loops*`, `/dmarc/*` in `crates/iris-api/tests/contract/deliverability.rs` — expect fail
- [X] T072 [P] [US4] Integration tests: DSN worker (VERP decode + classification + auto-suppress thresholds/rules); DMARC worker (zip/gzip aggregate parse); FBL provenance-gated suppression in `crates/iris-workers/tests/deliverability.rs` — expect fail
- [X] T073 [US4] Author migrations: dkim_domains, suppression_entries(+mailclass+TTL), tls_policies, bounce_rules, bounce_action_rules, dsn_messages, feedback_loops/fbl_domains/fbl_endpoints, dmarc_reports/records/domains (cite data-model `suppression_entries.expires_at`, `suppression_entries.mailclass`, `tls_policies.mode`, `bounce_rules.min_attempts`, `bounce_rules.suppress_ttl`)
- [X] T074 [US4] Implement deliverability repositories + the suppression repo spanning Redis cache + DB mirror in `crates/iris-db/src/repo/deliverability.rs` + `crates/iris-redis` wiring
- [X] T075 [US4] Implement DKIM key generation + ensure the policy renderer signs for configured domains (extend iris-policy templates) (supports FR-028)
- [X] T076 [US4] Implement the `dsn` worker (consume `iris.dsn.events`: VERP decode, classify, capture, auto-suppress) + bounce-rules reset-to-defaults + test-diagnostic in `crates/iris-workers/src/dsn.rs`
- [X] T077 [US4] Implement the `dmarc` worker (consume `iris.dmarc.events`: decompress zip/gzip, parse → reports/records/domains + stats) in `crates/iris-workers/src/dmarc.rs`
- [X] T078 [US4] Implement FBL ingestion + provenance verification gate (`fbl_require_verification`) within the log-stream/dedicated path (supports FR-026)
- [X] T079 [US4] Implement domain-bounce-readiness check (MX/SPF/DKIM via DNS) in `crates/iris-api/src/handlers/domain_check.rs`
- [X] T080 [US4] Implement all deliverability handlers → make T071 green; ensure suppression consulted at SMTP time via policy (supports FR-029, FR-030)
- [X] T081 [P] [US4] Frontend: DKIM Domains, Suppressions, TLS Policy, Domain Bounce Readiness, Bounces, Bounce Actions, Feedback, DMARC Reports pages in `frontend/src/pages/{domain-safety,operations}/*`

**Checkpoint**: deliverability domain independently testable end-to-end.

---

## Phase 7: User Story 5 — Route inbound mail & scan for spam (P2)

**Goal**: inbound routes (maildir/forward/webhook) + optional per-route rspamd scan; rspamd results.
**Independent test**: each route type dispatches correctly through the stubbed reception pipeline; scan verdict recorded (quickstart US5).

- [X] T082 [P] [US5] Contract tests: `/inbound-routes*`, `/rspamd-results` in `crates/iris-api/tests/contract/inbound.rs` — expect fail
- [X] T083 [P] [US5] Integration test: rspamd-ingest worker persists verdicts; route dispatch selected by domain/type in `crates/iris-workers/tests/rspamd.rs` — expect fail
- [X] T084 [US5] Author migrations: inbound_routes (cite data-model `inbound_routes.type`, `inbound_routes.spam_scan`), rspamd_filter_results hypertable
- [X] T085 [US5] Implement inbound-route repository + rspamd-result repository in `crates/iris-db/src/repo/inbound.rs`
- [X] T086 [US5] Extend iris-policy to render inbound-route dispatch (maildir/forward/webhook) + optional rspamd scan in `smtp_server_message_received`/`get_queue_config` (supports FR-032/FR-033)
- [X] T087 [US5] Implement the `rspamd-ingest` worker (consume `iris.rspamd.results`) in `crates/iris-workers/src/rspamd.rs` → make T083 green
- [X] T088 [US5] Implement inbound-routes + rspamd-results handlers (`webhook:*`, `rspamd:read`) → make T082 green
- [X] T089 [P] [US5] Frontend: Inbound Routes + Rspamd Results pages in `frontend/src/pages/inbound/*`

**Checkpoint**: inbound routing independently testable.

---

## Phase 8: User Story 6 — Inbox placement monitoring (P3)

**Goal**: seed mailbox accounts (IMAP/POP3, encrypted creds), probes, placement, events, raw message, optional LLM header analysis.
**Independent test**: add account (verify connects, password never returned) → send probe → fetch/reconcile determines placement + events + raw; LLM analysis when configured (quickstart US6).

- [X] T090 [P] [US6] Contract tests: `/monitoring/accounts*`, `/monitoring/probes*` (incl. password never returned) in `crates/iris-api/tests/contract/monitoring.rs` — expect fail
- [X] T091 [P] [US6] Integration test: probe send → fetch worker sets placement + records events (stubbed mailbox) in `crates/iris-workers/tests/monitoring.rs` — expect fail
- [X] T092 [US6] Author migrations: monitoring_accounts (encrypted password), monitoring_probes, monitoring_probe_events (cite data-model `monitoring_accounts.password`, `monitoring_probes.placement`)
- [X] T093 [P] [US6] Implement IMAP + POP3 fetchers in `crates/iris-monitoring/src/{imap,pop3}.rs` with TLS + in-memory-only decrypted credentials
- [X] T094 [P] [US6] Implement the optional LLM client (header spam analysis + subject classification; graceful absence) in `crates/iris-llm/src/lib.rs` (supports FR-035)
- [X] T095 [US6] Implement the `monitoring` worker set (reconcile/schedule/fetch cadence from env+global settings; placement determination) in `crates/iris-workers/src/monitoring.rs` → make T091 green
- [X] T096 [US6] Implement monitoring handlers (`monitoring:*`): account CRUD + set-password (encrypted) + verify, probe send/list/raw/events → make T090 green
- [X] T097 [P] [US6] Frontend: Inbox Accounts + Inbox Probes pages + probe detail drawer in `frontend/src/pages/monitoring/*`

**Checkpoint**: ESP monitoring independently testable.

---

## Phase 9: User Story 7 — Operate, diagnose & maintain (P3)

**Goal**: dashboard (Prometheus) + queues control + ACME + retention + system monitor + event processors + subject classifications + global settings + tools (diagnose, RBL).
**Independent test**: dashboard renders; queue action executed+audited; cert request/renew; retention run; diagnose + RBL results (quickstart US7).

- [X] T098 [P] [US7] Contract tests: `/dashboard/*`, `/queues*`, `/acme/*`, `/retention*`, `/system-monitor*`, `/event-processors*`, `/subject-classifications*`, `/global-settings`, `/tools/*` in `crates/iris-api/tests/contract/operations.rs` — expect fail
- [X] T099 [P] [US7] Integration tests: service-control worker executes queue/service commands; acme-renewer renews before expiry; retention worker compresses/drops chunks in `crates/iris-workers/tests/operations.rs` — expect fail
- [X] T100 [US7] Author migrations: global_settings (singleton), subject_classifications, event_processors, retention_policies, system_monitor/monitor_settings, acme_accounts/certificates/dns_providers (cite data-model `global_settings.suppression_ttl`, `global_settings.auto_suppress_hard_bounces`, `global_settings.soft_bounce_threshold`, `global_settings.fbl_require_verification`, `event_processors.driver` (enum redis|webhook|greenarrow), `retention_policies.compress_after`, `retention_policies.drop_after`, `acme_certificates.expires_at`, `acme_certificates.status`)
- [X] T101 [US7] Implement remaining repositories (dashboard reads over continuous aggregates, global settings, classifications, event processors, retention, system monitor, acme) in `crates/iris-db/src/repo/operations.rs`
- [X] T102 [US7] Implement the Prometheus client + dashboard use cases (summary, metrics timeseries, system metrics, queue-time histogram, mailclass + recipient-domain stats, warmup stats) in `crates/iris-api/src/handlers/dashboard.rs`
- [X] T103 [US7] Implement the `service-control` worker (consume `iris.queue.commands` + `iris.service.commands`, execute against MtaAdapter, audit) in `crates/iris-workers/src/service_control.rs`
- [X] T104 [P] [US7] Implement iris-acme (account, issue/renew/delete, DNS-01 provider registry, HTTP-01 responder) + the `acme-challenge` and `acme-renewer` workers in `crates/iris-acme` + `crates/iris-workers/src/acme.rs`
- [X] T105 [P] [US7] Implement the `retention`, `sysmon`, `warmup`, `classification` workers in `crates/iris-workers/src/{retention,sysmon,warmup,classification}.rs`
- [X] T106 [US7] Implement the SMTP notifier (system-monitor test notification) in `crates/iris-db/src/smtp_notifier.rs` (or `iris-core` service)
- [X] T107 [US7] Implement queues, event-processors (+test, drivers redis/webhook/greenarrow), subject-classifications, global-settings, retention(+run), system-monitor, diagnose, rbl-check, acme handlers → make T098 green
- [X] T108 [P] [US7] Frontend: Dashboard + panels, Queues, ACME/TLS Certificates, Retention, System Monitor, Event Processors, Subject Classifications, Feedback Loops, Global Settings, Service Control, Diagnose, RBL Check pages in `frontend/src/pages/*`

**Checkpoint**: operations domain independently testable.

---

## Phase 10: User Story 8 — GreenArrow-compatible injection API (P3)

**Goal**: managed injection credentials + a GreenArrow-compatible injection listener that authenticates and hands messages to the sending pipeline.
**Independent test**: create credential + set password (encrypted) → inject with valid credential accepted, invalid rejected (quickstart US8).

- [X] T109 [P] [US8] Contract tests: `/injection-credentials*` (incl. password never returned) in `crates/iris-api/tests/contract/injection.rs` — expect fail
- [X] T110 [P] [US8] Integration test: injection endpoint authenticates credential; invalid/disabled rejected in `crates/iris-api/tests/injection_live.rs` — expect fail
- [X] T111 [US8] Author migration: injection_credentials (encrypted password + listener settings) (cite data-model `injection_credentials.password`)
- [X] T112 [US8] Implement injection-credential repository + use cases (CRUD, set-password encrypted) in `crates/iris-db/src/repo/injection.rs`
- [X] T113 [US8] Implement the GreenArrow-compatible injection listener/endpoint authenticating credentials and enqueuing to the sending pipeline in `crates/iris-api/src/injection.rs` (supports FR-044)
- [X] T114 [US8] Implement injection-credentials admin handlers (`injection:*`) → make T109 green
- [X] T115 [P] [US8] Frontend: Injection API credentials page in `frontend/src/pages/security/InjectionCredentialsPage.vue`

**Checkpoint**: injection API independently testable.

---

## Phase 11: Polish & Cross-Cutting

- [X] T116 [P] Parity audit: checklist confirming every original nav item/operation maps to an endpoint+page or an approved omission (supports SC-002); record in `specs/001-kumomta-control-plane/parity-audit.md`
- [X] T117 [P] Harden validation on every request DTO (validator/garde) and add negative contract tests for 400/404/409 across domains
- [X] T118 [P] Secret-leak audit test: assert no secret column/field appears in any API response or log across the suite (supports SC-007)
- [X] T119 [P] Determinism/stability regression test over a large realistic snapshot; golden-file policy output in `crates/iris-policy/tests/golden.rs`
- [X] T120 [P] `deploy/docker/backend.Dockerfile` + `frontend.Dockerfile` (+ nginx conf) and a full-stack `deploy/compose` profile
- [X] T121 [P] `deploy/nfpm` Debian/RPM packaging + systemd unit + pre/post scripts
- [X] T122 [P] Docs: port/author `docs/` (architecture, configuration, kumomta-config, auth/authorization, per-domain) for iris-rs
- [X] T123 Verify coverage gate ≥80% per crate (`cargo llvm-cov`) and run the full quickstart validation; fix gaps
- [X] T124 [P] Smoke-test script (`scripts/smoke-test.sh`) running the quickstart scenarios against a stub-mode instance

---

## Dependencies & Execution Order

- **Setup (P1)** → **Foundational (P2)** block everything. No story starts until Phase 2 checkpoint passes.
- **User stories**: US1, US2, US3 are the P1 MVP and should be done in order (US2 preview/apply depends on the policy engine; US3 observation depends on the stream plumbing from Phase 2). US1 is independent of US2/US3 and can proceed in parallel with US2 once Foundational is done.
- **US4–US8** depend only on Foundational + their own migrations/repos; they are mutually independent and may be built in any order or in parallel by separate contributors. US4's suppression/DKIM extends the US2 policy engine, so US2 should precede US4.
- **Polish (P11)** last.
- Within a story: tests (contract/integration) first → migrations → repositories → use cases → handlers/workers → frontend.

## Parallel Opportunities

- Phase 1: T002–T007 all `[P]`.
- Phase 2: T008–T012, T013–T015, T018–T024, T027–T029 are largely `[P]` across different crates/files.
- Each story's contract/integration tests (`[P]`) are written together before implementation.
- Frontend tasks (`[P]`) in each story run alongside backend handlers once the contract is fixed.
- US4–US8 can be assigned to parallel contributors after the MVP.

## Implementation Strategy

- **MVP = Phase 1 + Phase 2 + US1 + US2 + US3** (Phase 3–5): a secure, RBAC-gated control plane that
  configures KumoMTA, applies policy (reload/restart-aware, lint-gated, deterministic), and observes mail
  flow — demonstrable end-to-end in stub mode. Tag a release at the Phase 5 checkpoint.
- Then layer US4 (deliverability), US5 (inbound), then the P3 stories (US6–US8) incrementally, each an
  independently testable slice.
- Keep the coverage gate and parity audit green continuously; never apply an un-linted policy.

## Task Summary

- **Total tasks**: 126 (T026b and T030b inserted as Foundational remediations; suffixed IDs avoid renumbering)
- **By phase**: Setup 7 (T001–T007) · Foundational 26 (T008–T031 + T026b, T030b) · US1 13 (T032–T044) · US2 16 (T045–T060) · US3 10 (T061–T070) · US4 11 (T071–T081) · US5 8 (T082–T089) · US6 8 (T090–T097) · US7 11 (T098–T108) · US8 7 (T109–T115) · Polish 9 (T116–T124)
- **Suggested MVP**: US1 + US2 + US3 (after Setup + Foundational)
