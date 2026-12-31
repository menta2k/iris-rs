# Tasks: Sending Domain Onboarding Wizard

**Input**: [spec.md](spec.md), [plan.md](plan.md), [research.md](research.md), [data-model.md](data-model.md), [contracts/onboarding-api.md](contracts/onboarding-api.md), [quickstart.md](quickstart.md)

Tests come before the code they test (constitution III). `[P]` = can run beside its neighbours: other files, no open dependency.

## Phase 1: Setup

- [ ] T001 Create branch `038-domain-onboarding-wizard` from `master` (after spec 037 is merged) and move the routing block of `crates/iris-policy/src/templates/policy.lua.jinja` into an include `crates/iris-policy/src/templates/routing.lua.jinja`; the golden and determinism tests in `crates/iris-policy/tests/` must stay byte-identical — **Not done**: no branch yet (waits for the user's approval) and no include; the lines were added in place, see research.md.
- [x] T002 Settle research R4: read a `Delivery` record of the trial stack and write into `specs/038-domain-onboarding-wizard/research.md` whether it carries the DKIM signing domain — Settled: it does not, see research.md.

## Phase 2: Foundational (blocks all stories)

- [x] T003 Migration `crates/iris-db/migrations/0045_domain_onboarding.sql`: tables per data-model.md `domain_onboardings` (all fields, incl. `domain_onboardings.state`, `domain_onboardings.skipped`, `domain_onboardings.test_token`) and `onboarding_tests`, and column `routing_rules.match_sender_domain` with the extended `match_type` check
- [x] T004 [P] Tests then code: `Onboarding`, `OnboardingState`, `Choices` and domain normalisation (capitals, trailing dot, URL, address; data-model.md `domain_onboardings.domain`) in `crates/iris-core/src/onboarding.rs` with tests in `crates/iris-core/tests/onboarding.rs`
- [x] T005 [P] Tests then code: `OnboardingRepository` trait in `crates/iris-core/src/repo.rs` and `crates/iris-db/src/repo/onboarding.rs` (create-or-get, get, list, patch, record test, last tests, count tests in the last hour, activate, abandon), PG tests in `crates/iris-db/tests/onboarding.rs`
- [x] T006 Tests then code: routing rule kind `sender_domain` in `crates/iris-core/src/entity.rs` (data-model.md `routing_rules.match_sender_domain`: valid domain, other match columns empty), `crates/iris-db/src/repo/` routing rule queries, validation in `crates/iris-api/src/handlers/routing_rules.rs`, contract test in `crates/iris-api/tests/contract/`
- [x] T007 Tests then code: snapshot gains the rule's sender domain and `onboarding_tests`, `needed_format()` returns 6 only when either is used, in `crates/iris-core/src/snapshot.rs`, `crates/iris-core/src/config_history.rs`, `crates/iris-db/src/repo/config_catalog.rs`
- [x] T008 Tests then code in `crates/iris-policy/tests/onboarding.rs` and `crates/iris-policy/src/templates/routing.lua.jinja`: a `sender_domain` rule routes by the From domain (lower-cased, lint-gated, value through `lua_str`); a test route honours `X-Iris-Onboarding` only with the right token and From domain and removes the header; without either the output is byte-identical; simulator stub in `crates/iris-simulator/src/prelude.lua` if needed

## Phase 3: User Story 1 — from nothing to "DNS is right" (P1) 🎯 MVP

**Independent test**: quickstart steps 1–3.

- [x] T009 [US1] Table-driven tests then code: `steps(inputs) -> [StepState; 12]` for the keys `domain, dkim, dns, verify, dmarc, bounce_domain` (others `missing`) in `crates/iris-core/src/onboarding_steps.rs`, tests in `crates/iris-core/tests/onboarding_steps.rs`: DNS silent gives `unknown`, DMARC missing gives `warning`, wrong DKIM key names the difference
- [ ] T010 [P] [US1] Tests then code: SPF check against the sending IPs of one group (names the IPs not allowed, proposes the record) in `crates/iris-core/src/domain_health.rs` — **Not built**: the existing check against all enabled VMTA IPs is used; the wizard proposes the SPF record for the group's IPs.
- [x] T011 [US1] Contract tests then handlers `list`, `start`, `get`, `check` in `crates/iris-api/src/handlers/onboarding.rs` and routes in `crates/iris-api/src/routes.rs`: start generates the DKIM key pair inside Iris through the code of `handlers/domains.rs` (never accepts key material; optional `selector`), reuses an existing key, and `dkim` generates a replacement through the existing flow, refuses a non-existent domain (a failing name service refuses nothing), audits; permissions per contracts/onboarding-api.md; the token never in a response
- [x] T012 [P] [US1] `frontend/src/services/onboarding.ts` (types, calls) with tests in `frontend/tests/onboarding.spec.ts`
- [x] T013 [US1] Pages `frontend/src/pages/domain-safety/Onboardings.vue` (list, start) and `Onboarding.vue` (stepper) with `frontend/src/components/onboarding/StepDns.vue` (records with copy and state, Check again), `StepDmarc.vue`, `StepBounceDomain.vue`; route in `frontend/src/router/index.ts`, entry in `frontend/src/components/NavSidebar.vue`; vitest for the states done / warning / missing / unknown

## Phase 4: User Story 2 — choose the group and prove it (P1)

**Independent test**: quickstart steps 4–6.

- [x] T014 [US2] Tests then code: step keys `group, routing, simulation, test, delivery` in `crates/iris-core/src/onboarding_steps.rs` (group without usable IP is `missing`; an operator's own rule to the same group counts; delivery needs delivered and signed)
- [x] T015 [US2] Contract tests then handler `patch` in `crates/iris-api/src/handlers/onboarding.rs`: choosing `pool` creates or updates the wizard's rule (off, named after the domain) and records `created_rule`; `listeners`, `test_recipient`, `skipped` validated
- [x] T016 [P] [US2] Tests then handler `simulate`: the existing simulator on a copy of the snapshot with the rule on, in `crates/iris-api/src/handlers/onboarding.rs` — Built on the saved policy with the test message, see research.md.
- [x] T017 [US2] Extract the probe's sending into a shared function (from `crates/iris-workers/src/monitoring.rs`), then tests and handlers `test` and `tests` in `crates/iris-api/src/handlers/onboarding_test.rs`: 409 with pending changes, 429 over 5 per hour, 422 for a suppressed recipient or an inbound domain, the token header set, message id stored, fate (status, answer, cause, IP, signed_by, node) read from the mail log
- [ ] T018 [US2] If T002 found no signing domain in the log: record `d=`/`s=` for onboarding tests through log meta in `crates/iris-policy/src/templates/policy.lua.jinja` and `crates/iris-core/src/logrecord.rs`, with tests — **Not built**: "signed" comes from the simulation, see research.md.
- [x] T019 [US2] Components `StepGroup.vue`, `StepRouting.vue`, `StepSimulation.vue`, `StepTest.vue` (Apply config hint, send, result refreshing until final) in `frontend/src/components/onboarding/`, tests in `frontend/tests/onboarding.spec.ts`; `sender_domain` as a match type on the Routing page in `frontend/src/pages/outbound/resources.ts`

## Phase 5: User Story 3 — activate, resume, abandon (P2)

**Independent test**: quickstart steps 7 and 9.

- [x] T020 [US3] Tests then code: step key `activate` and `missing_required()` in `crates/iris-core/src/onboarding_steps.rs`
- [x] T021 [US3] Contract tests then handlers `activate` (one transaction: rule on, Allowed From of the chosen listeners that have a list, state; 409 with the missing step keys; audit) and `abandon` (removes only what is named, was created by the wizard and is used by nothing else) in `crates/iris-api/src/handlers/onboarding.rs`
- [x] T022 [US3] `StepActivate.vue`, the abandon dialog naming each item, and list columns state / next step / who / when in `frontend/src/pages/domain-safety/Onboardings.vue`; tests

## Phase 6: Polish

- [ ] T023 [P] Live scenario `domain-onboarding` in `tests/e2e-behavior` following quickstart.md steps 1–9 against real KumoMTA — **Not as a harness scenario**: run once as a single-node trial against real KumoMTA (28 checks), see research.md.
- [x] T024 [P] `docs/domain-onboarding.md` and a release-notes section in `docs/release-notes.md` (new page, From-domain routing, format 6: update all nodes first)
- [x] T025 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, frontend lint / type check / vitest / build; independent code review and a security look at the token route and the test-send endpoint; browser check of the page at desktop and phone width

## Dependencies

- Phase 2 before all stories. T006 → T007 → T008. T003 before T005, T006.
- US1 (T009–T013) needs T003–T005 only: it can ship alone as "DNS assistant".
- US2 needs US1's page and T006–T008. US3 needs US2.
- Parallel: T004 ‖ T005; T010 ‖ T012; T016 ‖ T017; T023 ‖ T024.

## Implementation strategy

MVP = Phases 1–3. Then US2 (the proof), then US3 (the guard). Each phase ends with its independent test and a green workspace.
