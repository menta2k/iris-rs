# Tasks: Signed return addresses

## Phase 1: Foundation

- [x] T001 Pattern rules with unit tests, and the secret repository trait, in `crates/iris-core/src/return_address.rs` (`data-model.md`: `GlobalSettings.bounce_domain`)
- [x] T002 `key_path` and the policy format per snapshot in `crates/iris-core/src/snapshot.rs`
- [x] T003 Migration `crates/iris-db/migrations/0038_signed_return_addresses.sql` and repositories (`data-model.md`: `GlobalSettings.signed_return_addresses`, `ReturnAddressSecret.id`, `ReturnAddressSecret.secret_enc`)

## Phase 2: US1

- [x] T004 [US1] Policy tests in `crates/iris-policy/tests/return_address.rs`
- [x] T005 [US1] `crates/iris-policy/src/apply.rs` and `templates/return_address.lua.jinja`
- [x] T006 [US1] Secret file per node in `crates/iris-workers/src/return_address.rs`, wired in `bin/iris/src/main.rs`, with tests
- [x] T007 [US1] Settings API and its refusals in `crates/iris-api/src/handlers/operations.rs`, with contract tests
- [x] T008 [US1] Switch and pattern in `frontend/src/pages/operations/Operations.vue`

## Phase 3: US2

- [x] T009 [US2] DNS checks in `crates/iris-selftest/src/dns.rs`, used by `handlers/self_test.rs`, with tests
- [x] T010 [US2] DNS records: `handlers/return_address.rs` and `frontend/src/components/ReturnAddressRecords.vue`, with tests

## Phase 4: US3

- [x] T011 [US3] Recognise both secrets without a restart in `crates/iris-workers/src/{dsn,fbl}.rs`, with tests

## Phase 5: Finish

- [x] T012 Docs: `docs/configuration.md`, `docs/policy-parity-004.md`, `docs/release-notes.md`, `configs/iris.example.yaml`
- [x] T013 Real KumoMTA, security review, all checks, screenshots

Order: phases one after the other. MVP: phases 1 and 2.
