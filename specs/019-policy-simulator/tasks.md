# Tasks: Policy simulator

**Input**: [spec](./spec.md), [plan](./plan.md), [data model](./data-model.md), [API](./contracts/simulator-api.md)

## Phase 1: Foundation

- [ ] T001 Crate `crates/iris-simulator` with `mlua`; check that the release build works
- [ ] T002 [P] Sandbox tests: no files, no commands, endless loop, memory, unknown function in `crates/iris-simulator/tests/sandbox.rs`

## Phase 2: User Story 1 - Simulate (P1)

- [ ] T003 [P] [US1] Tests with policies from the real renderer: rule types, inbound routes, allowed senders, suppression, VERP, pinning, TLS, DKIM in `crates/iris-simulator/tests/policy.rs`
- [ ] T004 [US1] Engine, `kumo` module, message object, result
- [ ] T005 [US1] Endpoint with contract tests; page

## Phase 3: User Story 2 - Compare (P1)

- [ ] T006 [P] [US2] Tests for targets, node and differences
- [ ] T007 [US2] Endpoint and page

## Phase 4: User Story 3 - Saved tests (P3)

- [ ] T008 [P] [US3] Tests (data-model.md `policy_tests.name`, `policy_tests.message`, `policy_tests.expected`)
- [ ] T009 [US3] Migration, repository, endpoints, notice at the preview

## Phase 5: Polish

- [ ] T010 Comparison with real kumod, at least 20 messages (SC-001)
- [ ] T011 [P] Docs, OpenAPI, release notes; full suite; security review; record results
