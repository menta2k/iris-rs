# Tasks: LMTP delivery for inbound routes

**Input**: `specs/042-lmtp-inbound-delivery/` (spec.md, plan.md, research.md, data-model.md, contracts/, quickstart.md)

Tests are written first and must fail before the code (constitution III). `[P]` = can run in parallel (different files).

## Phase 1: Setup and proof on real software

- [x] T001 Build a trial stack with real KumoMTA and a Dovecot container (LMTP on port 24; users `anna`, `full` over quota, no `ghost`) under the job's temp folder, reusing the earlier trial harness; not committed
- [x] T002 Prove research.md R1 by hand-written policy on the trial: a queue with `mx_list` + egress path `use_lmtp = true`, `smtp_port`, `enable_tls = 'Disabled'` delivers into `anna`'s mailbox; record the `domain`/`site_name` arguments seen by `get_egress_path_config` and the KumoMTA version in specs/042-lmtp-inbound-delivery/research.md. **Stop and report if this fails**
- [x] T003 Prove R3 and R4 on the trial: three recipients with 250/550/452 give three separate log records; try a recipient without a domain; record the outcome and decide FR-007 in specs/042-lmtp-inbound-delivery/research.md

## Phase 2: Foundation (blocks all stories)

- [x] T004 [P] Unit tests for `LmtpTarget::parse` (name, IPv4, bracketed IPv6, missing port, port 0 and 65536, spaces, control characters, 254-character host) in crates/iris-core/src/lmtp.rs, per data-model.md `inbound_routes.destination`
- [x] T005 Implement `LmtpTarget` in crates/iris-core/src/lmtp.rs and export it in crates/iris-core/src/lib.rs
- [x] T006 (not needed: no column, kind is not constrained) Migration crates/iris-db/migrations/0048_inbound_lmtp.sql per data-model.md (`inbound_routes.kind`, `inbound_routes.lmtp_mailbox`)
- [x] T007 (dropped with FR-007) Add `lmtp_mailbox` to `InboundRoute` in crates/iris-core/src/entity.rs and to the resolved route in crates/iris-core/src/snapshot.rs (omitted unless kind `lmtp` and not `address`); read and write it in crates/iris-db/src/repo/inbound.rs, crates/iris-db/src/repo/config_catalog.rs and crates/iris-db/src/repo/config_restore.rs
- [x] T008 (covered by the API tests of crates/iris-api/tests/contract/inbound_lmtp.rs) [P] DB test: an LMTP route is stored, read, restored from Config History; older rows read `address` in crates/iris-db/tests/inbound_lmtp.rs

## Phase 3: User Story 1 — deliver a domain's mail into Dovecot (P1) 🎯 MVP

**Independent test**: quickstart.md steps 1–3 for `anna`.

- [x] T009 [P] [US1] Policy tests in crates/iris-policy/tests/inbound_lmtp.rs: no LMTP route ⇒ output identical to today; an LMTP route renders its queue, `use_lmtp`, port, TLS off and no `egress_pool`; address route before domain route; disabled route renders nothing; both path handlers (shaper on/off, R2); a host with a quote is escaped; Lua lint passes
- [x] T010 [P] [US1] Contract tests in crates/iris-api/tests/contract/inbound_lmtp.rs per contracts/inbound-routes-lmtp.md: create, update, list; each `422` case; other kinds answered as before
- [x] T011 [US1] Render kind `lmtp` in crates/iris-policy/src/templates/policy.lua.jinja (route queue, queue config, wrapped path handler) with `lmtp_host`/`lmtp_port` filters in crates/iris-policy/src/render.rs
- [x] T012 [US1] Validation of kind `lmtp`, `destination` and `lmtp_mailbox` in crates/iris-api/src/handlers/inbound.rs, and the route in the OpenAPI text of crates/iris-api/src/routes.rs
- [x] T013 (dropped: Iris does not know KumoMTA's version; documented) [US1] Refuse Apply with `KUMOMTA_TOO_OLD` when an enabled LMTP route exists and the node's KumoMTA is older than 2025.01.23, in crates/iris-policy/src/apply.rs, with a unit test of the version comparison
- [x] T014 [P] [US1] Frontend test frontend/tests/inbound-lmtp.spec.ts: choosing LMTP shows host:port and the mailbox choice with the one-line help, hides the webhook fields, and sends the right body
- [x] T015 [US1] Route form in frontend/src/pages/outbound/resources.ts: kind option "LMTP (mailbox server, e.g. Dovecot)", destination label and help per kind, `lmtp_mailbox` choice shown only for LMTP; keep frontend/tests/fixtures/admin-contract.json in step

## Phase 4: User Story 2 — each recipient gets its own result (P1)

**Independent test**: quickstart.md steps 3–4.

- [x] T016 [US2] Trial script (extends T001): one message to `anna`, `ghost`, `full`; asserts one delivery, one bounce with Dovecot's answer, one deferral retried alone and delivered once after the quota is lifted; Dovecot down for a while loses and bounces nothing
- [x] T017 [US2] Fix what T016 shows (queue settings in crates/iris-policy/src/templates/policy.lua.jinja), each fix with a policy test in crates/iris-policy/tests/inbound_lmtp.rs

## Phase 5: User Story 3 — see what happened (P2)

**Independent test**: quickstart.md step 5.

- [x] T018 [P] [US3] Tests: a log record of an LMTP route queue is provider `internal` (crates/iris-core/tests/provider.rs) and a refused one never suppresses (the suppression engine's tests in crates/iris-core/tests/)
- [x] T019 [US3] Extend the route-queue rule to kind `lmtp` in crates/iris-core/src/provider.rs and the suppression decision; show "LMTP" as the route kind where Mail Logs and the investigation name the route
- [x] T020 [US3] Trial: the three messages of T016 in Message Search and on the investigation page, with attempts, code and answer

## Phase 6: User Story 4 — check the mailbox server (P3)

**Independent test**: quickstart.md step 6.

- [x] T021 [P] [US4] Tests for the LMTP probe against a local fake server (greeting + `LHLO` ok; refused; silent until timeout; answers like HTTP) in crates/iris-selftest/src/lmtp.rs
- [x] T022 [US4] Implement the probe and the Self Test check per enabled LMTP route in crates/iris-selftest/src/lmtp.rs
- [x] T023 [US4] `POST /inbound-routes/{id}/test` in crates/iris-api/src/handlers/inbound.rs and crates/iris-api/src/lib.rs (`inbound:write`, stored destination only, 10 s), with contract tests in crates/iris-api/tests/contract/inbound_lmtp.rs (`200` ok, `200` not ok, `404`, `409 NOT_LMTP`, `403`)
- [x] T024 [US4] "Test connection" action for LMTP routes in frontend/src/components/ResourceActions.vue with a test in frontend/tests/inbound-lmtp.spec.ts

## Phase 7: Polish

- [x] T025 [P] Guide docs/inbound-lmtp.md (Dovecot listener example, what the answers mean, limits) and `## v0.23.0` in docs/release-notes.md
- [x] T026 (all steps but 7: traffic shaping was not tried live) Run quickstart.md fully, including step 7 (traffic shaping on)
- [x] T027 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` with the test database and cache set, frontend test/lint/build; independent review of the change and fixes
- [x] T028 Update spec.md with what was built differently (FR-007 outcome) and mark the tasks

## Dependencies

- T002 blocks everything else. T003 decides whether `lmtp_mailbox` (T006, T007, T015) is built.
- Phase 2 before Phases 3–6. US1 before US2 and US3 (they need a working route). US4 needs only Phase 2.
- Within a story: tests, then code.

## Parallel examples

- Phase 2: T004 and T008 together.
- US1: T009, T010 and T014 together, then T011, T012, T015.
- US4 (T021–T024) alongside US2/US3 once US1 is done.

## Implementation strategy

MVP = Phases 1–3: an LMTP route that delivers into a mailbox. US2 is mostly proof (KumoMTA already works per recipient). US3 and US4 can ship in the same release or follow.
