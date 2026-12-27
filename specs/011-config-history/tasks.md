---
description: "Task list for 011-config-history"
---

# Tasks: Configuration history, comparison and restore

**Input**: Design documents from `/specs/011-config-history/`

**Prerequisites**: plan.md, spec.md, research.md, data-model.md, contracts/config-history.md. Independent of specs 009 and 010 except for the migration number.

**Tests**: Required by constitution Principle III. Write them first and see them fail.

**Format**: `[ID] [P?] [Story] Description`. [P] = different files, no unfinished dependency.

## Phase 1: Setup

- [X] T001 Create `crates/iris-db/migrations/0026_config_history.sql` with the tables, constraints and first version from `data-model.md`, and test it in `crates/iris-db/tests/migrations.rs`
- [X] T002 [P] Add `similar` to `Cargo.toml`; add `Revision` and `VersionId` to `crates/iris-core/src/config_history.rs`

## Phase 2: Foundational

- [X] T003 [P] Failing test in `crates/iris-db/tests/config_versions.rs`: a snapshot assembled during a concurrent edit is entirely old or entirely new
- [X] T004 Assemble in one `REPEATABLE READ` transaction in `crates/iris-policy/src/snapshot.rs` and `crates/iris-db/src/repo/`
- [X] T005 Confirm the golden and determinism tests in `crates/iris-policy/tests/` pass unchanged (FR-015)

## Phase 3: User Story 1 - Apply what was reviewed (P1) 🎯 MVP

**Goal**: no unseen change is applied. **Independent test**: quickstart step 1.

- [X] T006 [P] [US1] Failing tests in `crates/iris-policy/tests/revision.rs`: match applies; mismatch touches neither the MTA nor state; scope-only and owner-only changes are detected; absent revision works as before
- [X] T007 [P] [US1] Failing contract tests in `crates/iris-api/tests/contract/config_versions.rs`: 409 `REVISION_CHANGED`, two simultaneous applies, refusal audited
- [X] T008 [US1] Compare and use one snapshot, under an advisory lock, in `crates/iris-policy/src/apply.rs` (FR-001, FR-002)
- [X] T009 [US1] Return `revision` from preview and accept the body in `crates/iris-api/src/handlers/kumo_config.rs` (FR-013)
- [X] T010 [US1] Send the revision and handle the refusal in `frontend/src/pages/operations/KumoConfig.vue`, with tests (FR-003)

**Checkpoint**: MVP, releasable alone. It does not need T001.

## Phase 4: User Story 2 - History and comparison (P1)

**Goal**: answer "what changed?". **Independent test**: quickstart steps 2 and 3.

- [X] T011 [P] [US2] Failing tests in `crates/iris-db/tests/config_versions.rs`: version saved with state or not at all; no version for an identical revision; pruning keeps the active one; rows cannot be updated
- [X] T012 [P] [US2] Failing tests in `crates/iris-policy/tests/diff.rs`: added, removed and changed for every entity; rename; stable order; masked URL credentials; pre-0.4 snapshot; property test that `diff(a, a)` is empty
- [X] T013 [US2] Implement `crates/iris-db/src/repo/config_versions.rs` with data-model.md `ConfigVersion.author`, `ConfigVersion.note`, `ConfigVersion.revision`, `ConfigVersion.init_checksum`, `ConfigVersion.snapshot`, `ConfigVersion.content`, `ConfigVersion.policy_format`, `ConfigVersion.epoch`, `ConfigVersion.summary` and `ConfigState.version`, for cluster and standalone (FR-004, FR-005, FR-014)
- [X] T014 [US2] Implement `crates/iris-policy/src/diff.rs` (FR-006, FR-010, FR-011)
- [X] T015 [US2] Contract tests, then versions, details and diff endpoints in `crates/iris-api/src/handlers/config_versions.rs`; add `changes` to preview (FR-007, FR-012)
- [X] T016 [US2] Add `frontend/src/components/ConfigDiff.vue`, `frontend/src/pages/operations/ConfigHistory.vue`, a note field on Apply and changes in the preview, with tests

## Phase 5: User Story 3 - Restore (P2)

**Goal**: safe way back. **Independent test**: quickstart steps 4 to 6.

- [X] T017 [P] [US3] Failing tests in `crates/iris-policy/tests/restore_plan.rs`: each obstacle in research D5, disabled and removed entries, file-based settings listed as not restorable
- [X] T018 [P] [US3] Failing tests in `crates/iris-db/tests/config_restore.rs`: all or nothing; changed revision refused; round trip gives an identical policy for generated configurations (SC-004)
- [X] T019 [US3] Implement the plan in `crates/iris-policy/src/restore_plan.rs` (FR-008)
- [X] T020 [US3] Implement the restore transaction in `crates/iris-db/src/repo/config_restore.rs`, recording data-model.md `ConfigRestorePending.from_version`, `ConfigRestorePending.revision` and `ConfigRestorePending.restored_by` (FR-009)
- [X] T021 [US3] Set data-model.md `ConfigVersion.restored_from` on the next matching apply in `crates/iris-policy/src/apply.rs`
- [X] T022 [US3] Contract tests, including missing permissions and not leader, then plan and restore endpoints with audit in `crates/iris-api/src/handlers/config_versions.rs` (FR-012, FR-013)
- [X] T023 [US3] Restore dialog with changes, disabled, removed and obstacles in `frontend/src/pages/operations/ConfigHistory.vue`, with tests

## Phase 6: User Story 4 - Effect per node (P3)

**Goal**: know which nodes change. **Independent test**: quickstart step 7.

- [X] T024 [P] [US4] Failing tests in `crates/iris-policy/tests/node_effect.rs`: one node's listener affects only that node with restart; owner change affects owner and peers
- [X] T025 [US4] Move identity building from `crates/iris-workers/src/config_reconcile.rs` to `crates/iris-policy/src/node_identity.rs`; existing reconcile tests pass unchanged
- [X] T026 [US4] Add `nodes` to preview and version details, and show them in the frontend

## Phase 7: Polish

- [X] T027 [P] Secret scan test over stored versions and diffs in `crates/iris-api/tests/contract/config_versions.rs` (SC-005)
- [X] T028 [P] Update OpenAPI and `docs/kumomta-config.md`; add the history page to navigation and `frontend/tests/nav.spec.ts`
- [X] T029 Check preview time with 500 entries and 10 nodes in an ignored test in `crates/iris-policy/tests/node_effect.rs`
- [X] T030 Security review of restore, then run quickstart.md in full and record the results here

## Dependencies

- US1 needs Phase 2. US2 needs US1 and T001. US3 needs US2. US4 needs only US1.

## Parallel examples

- T006 with T007; T011 with T012; T017 with T018. US4 alongside US2.

## Implementation strategy

US1 is small and removes a real risk, so it can ship early. Then US2, US3 and US4.

## Results (T030, 2026-12-27)

**Quickstart**: all steps passed on real KumoMTA 2026.12.14, on a single server and on three nodes. A restored version gave the same policy file. Browser checks of both pages passed, also at phone width.

**Security review of restore**: permissions, SQL, races and revocation were fine. Fixed:

- Address masking missed passwords with quotes, spaces or `/`. Addresses are now masked as a whole, and the stored policy is rendered from the masked snapshot.
- Refusals for not being the leader, a busy lock or an unknown version were not audited.
- Matching entries took cubic time. The migration could fail on an address with quotes.
- Found on the way and older than this spec: values were not escaped in the policy, so a webhook address could run Lua in KumoMTA. See `crates/iris-policy/tests/escaping.rs`.

**Accepted**: `vmta:read` shows the whole configuration, including domains and webhook addresses (FR-012), and Preview shows it unmasked. A refusal for lack of the basic `vmta:write` is not audited, as on every other endpoint.

**Tests first**: most code of this spec was written before its tests. Removing the revision check, the snapshot isolation, the epoch fence, the restore comparison and the escaping each made a test fail.
