# Tasks: API keys

## Phase 1: Foundation

- [x] T001 Table in `crates/iris-db/migrations/0037_api_keys.sql` per `data-model.md` (`ApiKey.name`, `ApiKey.key_hash`, `ApiKey.expires_at`)
- [x] T002 [P] Entity, name and expiry rules, trait in `crates/iris-core/src/api_key.rs` (`data-model.md`: `ApiKey.name`, `ApiKey.expires_at`), with unit tests
- [x] T003 [P] Make and hash keys in `crates/iris-auth/src/api_key.rs` (`data-model.md`: `ApiKey.hint`, `ApiKey.key_hash`), with unit tests

## Phase 2: US1 + US2 (MVP)

- [x] T004 [US1] Contract tests in `crates/iris-api/tests/contract/api_keys.rs`: permissions follow the user, disabled user, expiry, revocation, session-only operations, MFA step token, key shown once
- [x] T005 [US1] Repository in `crates/iris-db/src/repo/api_keys.rs` (`data-model.md`: `ApiKey.last_used_at`, limit of 20)
- [x] T006 [US1] Recognise keys and refuse MFA step tokens in `crates/iris-api/src/auth.rs`
- [x] T007 [US2] Endpoints in `crates/iris-api/src/handlers/api_keys.rs`, routes, OpenAPI
- [x] T008 [US2] Page `frontend/src/pages/security/ApiKeys.vue` and `frontend/src/components/ApiKeyTable.vue`, menu, tests

## Phase 3: US3

- [x] T009 [US3] Contract tests: administrators, owners protected, audit names the key
- [x] T010 [US3] `crates/iris-api/src/key_audit.rs`, wired in `bin/iris/src/main.rs`
- [x] T011 [US3] Keys of a user in `frontend/src/pages/security/Users.vue`

## Phase 4: Finish

- [x] T012 Docs: `docs/authorization.md`, `docs/release-notes.md`
- [x] T013 Security review, all checks, screenshots

Order: phases one after the other; [P] in parallel. MVP: phases 1 and 2.
