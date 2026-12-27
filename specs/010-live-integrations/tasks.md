---
description: "Task list for 010-live-integrations"
---

# Tasks: Live integrations

**Input**: Design documents from `/specs/010-live-integrations/`

**Prerequisites**: plan.md, spec.md, research.md, data-model.md, contracts/integrations.md; spec 009 Phases 1, 2 and 4 for US2 to US5 (US1 has no dependency on 009)

**Tests**: Required by constitution Principle III. Write them first and see them fail.

**Format**: `[ID] [P?] [Story] Description`. [P] = different files, no unfinished dependency.

## Phase 1: Setup

- [X] T001 Create `crates/iris-db/migrations/0024_live_integrations.sql` with all fields, constraints and row conversions from `data-model.md`, and test it on empty and populated databases in `crates/iris-db/tests/migrations.rs`
- [X] T002 [P] Add `lettre` to `Cargo.toml` and create `crates/iris-notify`
- [X] T003 [P] Add GreenMail, Pebble with `pebble-challtestsrv` and a mock Cloudflare API to `tests/integrations/docker-compose.yml`

## Phase 2: Foundational

- [X] T004 [P] Failing tests for mode resolution (research D4) in `crates/iris-config/tests/integrations.rs`
- [X] T005 Add integration modes to `crates/iris-config/src/lib.rs` and wiring in `bin/iris/src/integrations.rs` (FR-005, FR-006)
- [X] T006 [P] Failing tests, then `LeaderOnly` in `crates/iris-workers/src/leader_only.rs`: runs only on the leader, stops after losing leadership (FR-016)
- [X] T007 Contract test, then `GET /integrations` in `crates/iris-api/src/handlers/integrations.rs`, and `frontend/src/components/IntegrationBadge.vue`

## Phase 3: User Story 1 - No false success (P1) 🎯 MVP

**Goal**: every answer is true. **Independent test**: quickstart steps 1 to 4.

- [X] T008 [P] [US1] Failing tests in `crates/iris-mta/tests/submit.rs` against a scripted SMTP server: accepted, mixed recipients, permanent, temporary, disconnect before and after DATA, AUTH, pooled reuse
- [X] T009 [P] [US1] Failing contract tests for each status of `POST /inject` in `crates/iris-api/tests/contract/injection.rs`
- [X] T010 [P] [US1] Failing contract tests for `/service-control` and `/tools/rbl-check`, including hook failure and unknown lists, in `crates/iris-api/tests/contract/operations.rs`
- [X] T011 [US1] Implement SMTP submission and listener choice in `crates/iris-mta/src/submit.rs` (research D1)
- [X] T012 [US1] Use it in `crates/iris-api/src/handlers/injection.rs`; compare passwords in constant time (FR-001, FR-002)
- [X] T013 [US1] Add `ReloadService` to `crates/iris-mta/src/{lib,live}.rs`, call the adapter from `crates/iris-api/src/handlers/kumo_config.rs`, and remove `crates/iris-workers/src/service_control.rs` (FR-003)
- [X] T014 [P] [US1] Implement blocklist lookups in `crates/iris-api/src/handlers/rbl.rs` (FR-004)
- [X] T015 [US1] Make the event processor test in `crates/iris-api/src/handlers/operations.rs` return 409 "not connected" and label the page in `frontend/src/pages/outbound/resources.ts` (FR-007)
- [X] T016 [US1] Show real results and the node name in `frontend/src/pages/operations/{KumoConfig,Operations}.vue`, with tests
- [X] T017 [US1] Add scenario `inject-delivers` to `tests/e2e-behavior`: DKIM signed, routed, suppressed recipient rejected, allowed-sender list enforced

**Checkpoint**: MVP. Release on its own; it stops silent mail loss.

## Phase 4: User Story 2 - Inbox placement (P2)

**Goal**: real probes. **Independent test**: quickstart step 5. Needs T011.

- [X] T018 [P] [US2] Failing tests in `crates/iris-monitoring/tests/live.rs` against GreenMail: verify, wrong password, inbox, spam, missing, POP3 unknown, timeout
- [X] T019 [P] [US2] Failing tests in `crates/iris-workers/tests/monitoring.rs` for data-model.md `MonitoringProbe.status` transitions, 24-hour expiry and one failing account not blocking others
- [X] T020 [US2] Implement protocol choice and clear errors in `crates/iris-monitoring/src/protocol.rs`, returning data-model.md `MonitoringProbe.placement` (FR-008)
- [X] T021 [US2] Send probes, move data-model.md `MonitoringProbe.status` through its transitions and expire old probes in `crates/iris-workers/src/monitoring.rs`; start it as a leader-only worker (FR-009)
- [X] T022 [US2] Return the failure reason from `crates/iris-api/src/handlers/monitoring.rs` and show it and `unknown` placement in the frontend

## Phase 5: User Story 3 - Certificates (P2)

**Goal**: issued, installed, renewed. **Independent test**: quickstart steps 6 and 7.

- [X] T023 [P] [US3] Failing tests in `crates/iris-acme/tests/pebble.rs`: issue, renew, DNS timeout, authority error, resume after restart
- [X] T024 [P] [US3] Failing tests in `crates/iris-workers/tests/acme.rs`: retry times, old certificate kept on failure, one node only
- [X] T025 [US3] Verify with a real kumod that a reload serves a replaced certificate file; record the result in `research.md` D6 before T029
- [X] T026 [US3] Failing tests in `crates/iris-acme/tests/cloudflare.rs` (zone choice, refused token, rate limit, record removed after failure, token never in errors), then `DnsProvider` and the Cloudflare driver in `crates/iris-acme/src/{dns,cloudflare}.rs`
- [X] T027 [US3] Implement the ACME manager in `crates/iris-acme/src/live.rs` with data-model.md `AcmeAccount.directory_url` and `AcmeAccount.credentials_enc` (FR-010)
- [X] T028 [US3] Store data-model.md `AcmeCertificate.status`, `AcmeCertificate.cert_pem`, `AcmeCertificate.key_pem`, `AcmeCertificate.last_error`, `AcmeCertificate.attempts`, `AcmeCertificate.next_attempt_at`, `AcmeCertificate.fingerprint` and `AcmeCertificate.dns_provider_id` in `crates/iris-db/src/repo/acme.rs`; process pending and due rows in `crates/iris-workers/src/acme.rs` (FR-012, FR-013)
- [X] T029 [US3] Install files per node and reload in `crates/iris-workers/src/cert_files.rs`, with tests for permissions, atomic replace and a node that was offline (FR-011, FR-012)
- [X] T030 [US3] Contract tests, then certificate, account and DNS provider endpoints in `crates/iris-api/src/handlers/certificates.rs`, validating data-model.md `DnsProvider.name` and `DnsProvider.driver` and encrypting `DnsProvider.config_enc`
- [X] T031 [US3] Certificates page `frontend/src/pages/operations/Certificates.vue`: account, Cloudflare token with a test button, status, error, file paths to copy into a listener; with tests

## Phase 6: User Story 4 - Notifications (P3)

**Goal**: messages arrive. **Independent test**: quickstart step 8.

- [X] T032 [P] [US4] Failing tests in `crates/iris-notify/tests/`: SMTP accept and reject, webhook signature, redirect refused, private target refused, timeout
- [X] T033 [US4] Implement email and webhook in `crates/iris-notify/src/` and replace `send_test` in `crates/iris-core/src/notify.rs` (FR-014)
- [X] T034 [US4] Contract tests, then channel storage and endpoints in `crates/iris-db/src/repo/notifications.rs` and `crates/iris-api/src/handlers/notifications.rs` with data-model.md `NotificationChannel.name`, `NotificationChannel.kind`, `NotificationChannel.target`, `NotificationChannel.config`, `NotificationChannel.enabled` and `NotificationChannel.secret_enc`
- [X] T035 [US4] Notification channels page `frontend/src/pages/operations/Notifications.vue` with a test button, and tests in `frontend/tests/`

## Phase 7: User Story 5 - Retention (P3)

**Goal**: old data is removed, safely. **Independent test**: quickstart step 9.

- [X] T036 [P] [US5] Failing tests in `crates/iris-db/tests/retention.rs`: old chunks dropped, recent kept, unconfirmed deletes nothing, unknown table rejected
- [X] T037 [US5] Implement `crates/iris-db/src/repo/retention.rs` and `crates/iris-workers/src/retention.rs`, enforcing data-model.md `RetentionPolicy.table_name`, `RetentionPolicy.compress_after_days`, `RetentionPolicy.drop_after_days` and `RetentionState.confirmed_at`, and recording `RetentionState.last_run_at` and `RetentionState.last_result`; replace the planner in `periodic.rs` (FR-015)
- [X] T038 [US5] Contract tests, then retention endpoints in `crates/iris-api/src/handlers/retention.rs`, and the confirmation step on the Retention page

## Phase 8: Polish

- [X] T039 [P] Audit entries for every new action, with a test in `crates/iris-api/tests/contract/integrations.rs` that no secret appears in audit, logs or responses (FR-017, SC-005); confirm the golden tests in `crates/iris-policy/tests/` are unchanged (FR-018)
- [X] T040 [P] Update OpenAPI, `docs/configuration.md` and add `docs/certificates.md`; release note for `/inject` and `/service-control`
- [X] T041 Security review of injection, webhooks, key handling and retention SQL
- [X] T042 Run quickstart.md and record the results here
- [ ] T043 Repeat quickstart step 6 against Let's Encrypt staging with the real Cloudflare zone. Open: the owner supplies the scoped token

### Quickstart results (2026-12-27)

One node, release build, real kumod; GreenMail, Pebble and a mock Cloudflare API as the outside services.

| Step | Result |
|------|--------|
| 1 Injection | 1,000 messages with a restart through Iris (70 answers were 503) and again with `kill -9` of kumod (20 were 503); refused ones were sent again. Each time 1,000 accepted, 1,000 delivery records, 1,000 at the receiver, none twice. kumod stopped: 503. About 1,300 to 1,500 messages/s with 8 to 32 clients |
| 2 Signed | All DKIM signed. `X-Mail-Class: transactional` left through `v-transactional`, `bulk` through the two members of its pool |
| 3 Reload | Done, names the node |
| 4 Blocklist | `127.0.0.2` listed (SpamCop, Barracuda). Without DNS: unknown. Spamhaus refuses the resolver used: unknown |
| 5 Probe | Verified; inbox after 121 s. Wrong password: reason shown |
| 6 Certificate | Active after 20 s, served by kumod over STARTTLS. Renewed after 18 s, the new one served 255 s later |
| 7 Failed renewal | Error shown, old certificate still served |
| 8 Notification | Email and webhook delivered, signature correct |
| 9 Retention | 409 until confirmed, then 4 chunks deleted and 8 compressed |
| 10 Secret scan | No hits in log, audit, policy, database and 9 API answers |

Found by this run and fixed: certificates valid for less than 60 days were renewed over and over; a
certificate authority that lost the account blocked every renewal; probes failed if the mail server
asks for a password; Spamhaus showed "not listed" to a DNS server that it refuses.

Not tested: certificates on more than one node, and test coverage was not measured.

## Dependencies

- Setup → Foundational → US1. US2 needs T011. US3, US4 and US5 need only Phase 2 and can run in parallel. T029 needs T025.

## Parallel examples

- T008, T009, T010 and T014. After Phase 2: US3, US4 and US5 on separate branches.

## Implementation strategy

Release US1 first, right after spec 009 US1 and US2. The owner will start using injection once it works.
