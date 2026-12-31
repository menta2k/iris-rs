# Tasks: Suppression by cause

Tests come before the code they test. `[P]` = can run beside its neighbours.

## Phase 1: Recognition (US1)

- [X] T001 [US1] Corpus of at least 60 real answers with their cause in `crates/iris-core/tests/cause_corpus.rs`
- [X] T002 [US1] `Cause` and `recognise` in `crates/iris-core/src/cause.rs`
- [X] T003 [US1] `CausePolicy`, its validation and defaults in `crates/iris-core/src/cause_policy.rs`
- [X] T004 [US1] Optional `cause` on a bounce rule in `crates/iris-core/src/bounce_rule.rs`

## Phase 2: Storing (US1, US2, US4)

- [X] T005 Migration `0044_suppression_causes.sql`: policies with defaults, failures, history, events, stats, seen keys, `bounce_rules.cause`, `global_settings.max_retry_secs`
- [X] T006 [US1] Tests of counting within a period, escalation, watch, FR-012 and the whole domain in `crates/iris-db/tests/cause_effect.rs`
- [X] T007 [US1] `IngestEffect::CauseFailure` and `crates/iris-db/src/repo/cause_effect.rs`
- [X] T008 [US2] `ingest_attempt` with and without storing, counted once
- [X] T009 [P] [US1] Repository of policies, events and numbers in `crates/iris-db/src/repo/causes.rs`

## Phase 3: Deciding (US1, US2)

- [X] T010 [US1] Tests of the decision for final failures and attempts in `crates/iris-workers/tests`
- [X] T011 [US1] Decision in `crates/iris-workers/src/settings.rs` and attempts in `log_stream.rs`
- [X] T012 [US2] A bounce made by Iris for a suppressed recipient has no effect

## Phase 4: Generated policy (US2, US3, US6)

- [X] T013 Tests in `crates/iris-policy/tests/causes.rs`: each part only when wanted, lint, unchanged default, format 5
- [X] T014 Snapshot fields, resolution in `apply.rs`, template parts
- [X] T015 [US6] `max_retry_secs` in global settings (core, db, api, validation)

## Phase 5: API and pages (US4, US5)

- [X] T016 Contract tests `crates/iris-api/tests/contract/suppression_causes.rs`
- [X] T017 Handlers `suppression_causes.rs`, try with cause, `cause` in mail records and timelines, OpenAPI
- [X] T018 [P] Page Suppression Causes with tests
- [X] T019 [P] Cause on Bounce Rules, in Mail Logs and Message Search; "Retry mail for" on the Operations Console

## Phase 6: Proof and words

- [X] T020 Three nodes with real KumoMTA: missing domain refused; mailbox full suppressed after three attempts and the waiting message ended; retry time; watch only; unchanged default
- [X] T021 `docs/suppression-causes.md`, release notes v0.18.0
- [X] T022 Format, clippy, whole test suite, frontend checks
