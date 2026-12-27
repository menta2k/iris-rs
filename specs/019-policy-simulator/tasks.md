# Tasks: Policy simulator

**Input**: [spec](./spec.md), [plan](./plan.md), [data model](./data-model.md), [API](./contracts/simulator-api.md)

## Phase 1: Foundation

- [X] T001 Crate `crates/iris-simulator` with `mlua`; check that the release build works
- [X] T002 [P] Sandbox tests: no files, no commands, endless loop, memory, unknown function in `crates/iris-simulator/tests/sandbox.rs`

## Phase 2: User Story 1 - Simulate (P1)

- [X] T003 [P] [US1] Tests with policies from the real renderer: rule types, inbound routes, allowed senders, suppression, VERP, pinning, TLS, DKIM in `crates/iris-simulator/tests/policy.rs`
- [X] T004 [US1] Engine, `kumo` module, message object, result
- [X] T005 [US1] Endpoint with contract tests; page

## Phase 3: User Story 2 - Compare (P1)

- [X] T006 [P] [US2] Tests for targets, node and differences
- [X] T007 [US2] Endpoint and page

## Phase 4: User Story 3 - Saved tests (P3)

- [X] T008 [P] [US3] Tests (data-model.md `policy_tests.name`, `policy_tests.message`, `policy_tests.expected`)
- [X] T009 [US3] Migration, repository, endpoints, notice at the preview

## Phase 5: Polish

- [X] T010 Comparison with real kumod, at least 20 messages (SC-001)
- [X] T011 [P] Docs, OpenAPI, release notes; full suite; security review; record results

## Results

- SC-001: 34 messages were sent to a real KumoMTA (one node, all kinds of rules, suppression, maildir and forward routes, listeners with login and allowed senders). Decision, answer, queue and sending VMTA were those of the simulator for all 34.
- SC-002: a run takes a few milliseconds; two saved tests over the API took 15 ms.
- A policy with traffic shaping and a TSA address starts on a real KumoMTA and delivers, also if the TSA daemon does not answer (the fix of `3e58db3`).
- Full suite: 133 test programs, 908 tests, nothing skipped. Frontend: 26 files, 151 tests. clippy and fmt clean.

## Review

The comparison with the real KumoMTA found:

- Routing rules had no effect on forwarded mail, because KumoMTA knows the group of a queue only by its name. Fixed in the policy; the queue is now `group@iris_route_N`.
- The simulator gave the first rule as the reason, whichever applied.

An independent review found 7 points, all fixed or documented:

- A node that is behind was simulated with the active configuration instead of its own.
- A completed warm-up was shown with the number of its first day.
- Apply did not ask if the saved tests could not be run, or were run for another configuration.
- The answer for one message could be saved over another test.
- Versions now need `vmta:read`, and where inbound routes lead `webhook:read`. That `routing:read` can tell whether an SMTP user exists is documented.
- The new queue name of forward routes and the changed policy are in the release notes.
