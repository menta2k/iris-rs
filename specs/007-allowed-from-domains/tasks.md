# Tasks: Allowed From Domains (Submission Guardrail)

**Input**: Design documents from `/specs/007-allowed-from-domains/`
**Prerequisites**: plan.md, spec.md, research.md, data-model.md, contracts/listener-api.md, quickstart.md

**Tests**: INCLUDED and test-first — constitution III (Test-First, NON-NEGOTIABLE) mandates a failing
test before implementation at unit / integration / contract-e2e layers.

**Organization**: by user story (US1 P1, US2 P2, US3 P2). After the shared data layer (Foundational),
US1 (enforcement) and US2 (management) touch disjoint files and run in parallel.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: parallelizable (different files, no dependency on an incomplete task)
- Paths are repository-relative.

---

## Phase 1: Setup

- [X] T001 Create DB migration `crates/iris-db/migrations/0015_listener_allowed_from.sql` — forward-only additive: `ALTER TABLE listeners ADD COLUMN IF NOT EXISTS allowed_from_domains text[] NOT NULL DEFAULT '{}';` (per `data-model.md` §Storage & migration; mirrors `0014_listener_parity.sql`, leaves prior checksums untouched).

---

## Phase 2: Foundational (Blocking Prerequisites)

**⚠️ Blocks every user story**: the field must exist end-to-end and the workspace must compile before US work begins.

- [X] T002 Add `allowed_from_domains: Vec<String>` to `struct Listener` in `crates/iris-core/src/entity.rs`, documented, with the existing `Serialize`/`Deserialize` derives covering it (cites `data-model.md` → `Listener.allowed_from_domains`: `Vec<String>`, default empty, not secret).
- [X] T003 Normalize `allowed_from_domains` (trim, lowercase, dedupe, sort) in `ConfigSnapshot::sorted()` in `crates/iris-core/src/snapshot.rs` so identical logical config renders identical bytes (cites `data-model.md` → `Listener.allowed_from_domains` normalization/determinism; research R6; FR-006, FR-011).
- [X] T004 Thread the field through persistence in `crates/iris-db/src/repo/outbound.rs`: add to `NewListener`, to the `listeners` INSERT and UPDATE column lists/binds, and to the row mapping (`r.get("allowed_from_domains")`) — mirroring `relay_allowlist` (cites `data-model.md` → `Listener.allowed_from_domains` storage `text[]`).
- [X] T005 Restore compilation across all remaining `Listener`/`NewListener` construction sites by adding the new field (empty) : `crates/iris-core/src/repo.rs`, `crates/iris-db/tests/node_registry.rs`, `crates/iris-api/src/handlers/cluster.rs`, `crates/iris-workers/tests/config_reconcile.rs`, `crates/iris-policy/tests/golden.rs`, `crates/iris-policy/tests/determinism.rs`, `crates/iris-policy/tests/node_render.rs` (field defaults to empty; no behavior change).

**Checkpoint**: `cargo build --workspace` green; field present everywhere; default empty; rendered policy still byte-identical.

---

## Phase 3: User Story 1 - Reject a mistyped/unauthorized From domain (Priority: P1) 🎯 MVP

**Goal**: An authenticated submission whose `From:` domain is not on the opted-in listener's list is rejected `550 5.7.1`; an allowed one proceeds unchanged.

**Independent Test**: Seed one submission listener with `allowed_from_domains=["example.com"]`, apply+reload, submit authenticated `From: ...@example.com` (accepted) and `...@example.org` (rejected 550).

### Tests (write first — RED)

- [X] T006 [P] [US1] Render test in `crates/iris-policy/tests/golden.rs` (or a new `allowed_from.rs`): a snapshot with a guarded submission listener renders the gated `IRIS_ALLOWED_FROM` table + the guard block inside `smtp_server_message_received`, deterministically (stable across input ordering) (research R1/R2/R5).
- [~] T007 [P] [US1] (WIRED, live-infra-gated) Behavioral e2e scenario in `tests/e2e-behavior/src/scenarios/` wired via `tests/e2e-behavior/tests/standalone.rs`: authenticated submission on a listener with `allowed_from_domains=["example.com"]` — `From: no-replay@example.com` accepted; `From: no-replay@example.org` rejected `550 5.7.1` (quickstart §4; FR-002, FR-003; spec US1 #1/#2).

### Implementation (GREEN)

- [X] T008 [US1] In `crates/iris-policy/src/render.rs`, derive a render view: the sorted list of guarded listeners (`kind=="submission"` AND non-empty `allowed_from_domains`), each keyed by `bind:port`, plus an `any_guarded` flag; pass to the template context (research R1/R5; cites `data-model.md` → derived rendering view).
- [X] T009 [US1] In `crates/iris-policy/src/templates/policy.lua.jinja`, gated on `any_guarded`, emit the `IRIS_ALLOWED_FROM` lookup table and a guard at the top of `smtp_server_message_received`: short-circuit on null envelope sender; apply only when `msg:get_meta('authz_id') or msg:get_meta('authn_id')` AND `IRIS_ALLOWED_FROM[msg:get_meta('received_via')]` exists; reject with `kumo.reject(550, '5.7.1 sender domain not permitted')` when `string.lower(msg:from_header().domain)` is not in the set or `From:` is unparseable (research R1–R4; FR-002, FR-006, FR-007). Use the `lua_str`-safe pattern for rendered domains.
- [X] T010 [US1] Confirm the generated Lua passes the lint gate (`crates/iris-policy/src/lint.rs`); extend the lint allowance only if the new construct requires it (constitution V).

**Checkpoint**: US1 green — real kumod rejects a disallowed `From:` and accepts an allowed one; T006/T007 pass.

---

## Phase 4: User Story 2 - Manage the allowed-From list per listener (Priority: P2)

**Goal**: Operators add/remove allowed domains on a submission listener via the existing UI/API, with save-time domain validation; empty list = no restriction.

**Independent Test**: Create/update a submission listener with `["example.com"]` (persists); reject a malformed entry and a non-empty list on an inbound-mx listener.

### Tests (write first — RED)

- [X] T011 [P] [US2] Contract tests in `crates/iris-api/tests/contract/outbound.rs`: (a) create submission listener with `allowed_from_domains=["example.com"]` → 2xx, GET returns it lowercased; (b) malformed entry (`"cars .bg"`, `"a@b"`, `""`) → 400, not persisted; (c) non-empty list on `inbound-mx` → 400; (d) field omitted → `[]` (contracts/listener-api.md).
- [X] T012 [P] [US2] Frontend test under `frontend/tests/`: the "Allowed From domains" field is shown only for `kind=="submission"` and an invalid domain surfaces a validation error (contracts/listener-api.md).

### Implementation (GREEN)

- [X] T013 [US2] In `crates/iris-api/src/handlers/outbound.rs`: add `allowed_from_domains` to `ListenerBody`, `into_new()`, and `listener_json()`; in `ListenerBody::validate()` validate each entry as a well-formed domain (non-empty trimmed, ≤253, no whitespace, no `@`, valid labels; store lowercased) and reject a non-empty list when `kind != "submission"` (cites `data-model.md` → `Listener.allowed_from_domains` entry constraints; research R7; FR-009, FR-001).
- [X] T014 [P] [US2] In `frontend/src/pages/outbound/resources.ts`: add the "Allowed From domains" `FieldSpec` (one-per-line list, `showWhen` kind == submission) and the `allowed_from_domains: string[]` client type (contracts/listener-api.md; FR-008).
- [X] T015 [P] [US2] (N/A — contract uses generic envelopes, no per-field listener schema; drift-guard test enforces parity) Update the OpenAPI listener schema to add `allowed_from_domains: string[]` with the validation notes, keeping contract and client in sync (constitution IV).

**Checkpoint**: US2 green — operators manage lists safely; T011/T012 pass.

---

## Phase 5: User Story 3 - No change unless opted in; exemptions hold (Priority: P2)

**Goal**: Zero change when no list is configured (byte-identical render); inbound-MX, unauthenticated, and bounce/null-sender traffic are never gated.

**Independent Test**: With no guarded listener, render is byte-identical to pre-feature; a disallowed `From:` on an inbound-MX listener and a null-sender bounce are not rejected.

### Tests

- [X] T016 [P] [US3] Byte-identical-default regression in `crates/iris-policy/tests/golden.rs` and `crates/iris-policy/tests/determinism.rs`: a snapshot where no listener has a non-empty `allowed_from_domains` renders bytes identical to the pre-feature golden, and checksums are unchanged (FR-005, SC-003).
- [~] T017 [US3] (WIRED, live-infra-gated: null-sender exemption covered in the scenario; inbound-mx exemption covered by render test) Extend the behavioral e2e scenario (`tests/e2e-behavior`): a disallowed `From:` received on an inbound-MX listener is NOT rejected by the guardrail; a null-sender (`<>`) bounce is never rejected; an unauthenticated submission (where permitted) is not gated (FR-004, SC-006; spec US3 #2/#3). Also confirm the R1 `received_via` attribution against the live node and, if a wildcard bind reports a resolved IP, adjust T008/T009 to key by port.

**Checkpoint**: US3 green — guarantees locked; existing flows provably unaffected.

---

## Phase 6: Polish & Cross-Cutting

- [X] T018 [P] Document the feature: add an "Allowed From domains" note to the listener/authorization docs (`docs/authorization.md` and/or the listener doc), including the 550 behavior and submission-only scope.
- [X] T019 [P] Full quality gate: `cargo fmt --check`, `cargo clippy --workspace -D warnings`, `cargo test --workspace`, and `cd frontend && npm run test && npm run build && npm run lint`; coverage ≥ 80% per touched crate and not regressed (constitution III, Dev Workflow gates).
- [~] T020 (needs live seeded stack) Execute `quickstart.md` end-to-end against a running seeded stack; record results (steps 1–5, incl. the R1 attribution confirmation).
- [X] T021 [P] Update memory: add/append `spec-007-allowed-from-domains.md` and the `MEMORY.md` index line (status, branch, key gotchas: received_via attribution, byte-identical gate, from_header().domain).

---

## Dependencies & Execution Order

- **Setup (T001)** → **Foundational (T002–T005)** block everything.
- After Foundational: **US1 (T006–T010)** and **US2 (T011–T015)** are independent (disjoint files) and run in parallel. **US3 T016** needs only Foundational; **US3 T017** needs US1's renderer (T008/T009).
- **Polish (T018–T021)** after US1–US3.

### Parallel opportunities

- Within US1: T006 ∥ T007 (tests, different files) before T008→T009→T010 (same render path, sequential).
- Within US2: T011 ∥ T012 (tests); then T013 (backend) ∥ T014 (frontend) ∥ T015 (OpenAPI).
- US1 ∥ US2 entirely after Foundational.
- Polish: T018 ∥ T019 ∥ T021 (T020 after the code lands).

## Implementation Strategy

**MVP = Setup + Foundational + US1** — delivers the actual guardrail (reject the mistyped `From:`),
testable by seeding config directly. US2 then makes it operator-manageable; US3 locks the
no-regression and exemption guarantees. Ship incrementally in that order.

## Constrained-field citation check

`Listener.allowed_from_domains` (the only constrained field, defined in `data-model.md`) is cited in
its implementing tasks: T002 (type/default), T003 (normalization/determinism), T004 (storage `text[]`),
T013 (entry validation constraints). No other constrained fields exist.
