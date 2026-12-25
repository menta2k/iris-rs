---
description: "Task list: Tools → Self Test (System Health Doctor)"
---

# Tasks: Tools → Self Test (System Health Doctor)

**Input**: Design documents from `/specs/006-tools-self-test/`
**Prerequisites**: plan.md, spec.md, research.md, data-model.md, contracts/self-test-api.yaml
**Tests**: INCLUDED — constitution III (Test-First) is NON-NEGOTIABLE. Engine tests use fake
`DnsProbe`/`TlsProbe` (deterministic, no network); write them before the implementation they cover.

## Format: `[ID] [P?] [Story] Description`
- **[P]**: parallelizable (different files, no incomplete dependency)
- **[Story]**: US1 / US2 / US3 (setup/foundational/polish carry no story label)

## Path Conventions (from plan.md — web app: Rust workspace + Vue SPA)
- Engine crate: `crates/iris-selftest/`
- API: `crates/iris-api/src/`
- Permissions: `crates/iris-core/src/permission.rs`
- Frontend: `frontend/src/`

---

## Phase 1: Setup (Shared Infrastructure)

- [X] T001 Create the `crates/iris-selftest/` crate: `Cargo.toml` (deps: `tokio`, `serde`, `chrono`, `thiserror`, `futures`; `hickory-resolver`, `tokio-rustls`, `webpki-roots`, and an x509 parser gated to the live probes) and empty `src/lib.rs` with the module declarations (`report`, `target`, `probe`, `dns`, `tls`, `dkim`, `engine`, `live`).
- [X] T002 Add `iris-selftest` to the workspace members in the root `Cargo.toml` and make `iris-api` depend on it; confirm `cargo build -p iris-selftest` and `cargo build -p iris-api` succeed.
- [X] T003 [P] Confirm `cargo fmt`/`cargo clippy` run clean on the new crate skeleton (no warnings gate per constitution II).

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: Typed model, I/O-boundary traits, and the isolation/timeout engine backbone every check plugs into. MUST complete before any user story.

- [X] T004 [P] Define the report types in `crates/iris-selftest/src/report.rs` per data-model.md: `CheckStatus` (data-model.md `CheckStatus`: pass|warn|fail|unknown), `CheckCategory` (data-model.md `CheckCategory`: dns|dkim|spf|tls), `AggregateVerdict` (data-model.md `AggregateVerdict`: healthy|warnings|failures) — all `Serialize` with the exact lowercase wire strings from contracts/self-test-api.yaml.
- [X] T005 [P] Define `CheckResult` in `crates/iris-selftest/src/report.rs` per data-model.md `CheckResult`: `category`, `target_label` (non-empty), `check_name` (non-empty), `status`, `observed: Option<String>` (MUST exclude secret/private-key material — constitution VIII), `hint: Option<String>`. Encode the invariant `status != pass ⇒ hint.is_some()` via a constructor (e.g. `CheckResult::new`/`pass`/`fail`/`warn`/`unknown`) rather than public fields.
- [X] T005a Write the unit test for the `CheckResult` invariant in `crates/iris-selftest/tests/report.rs` (any non-`pass` result carries a `hint`; `pass` may omit it) — RED before T005's constructor is final.
- [X] T006 [P] Define `SelfTestReport` + `CheckGroup` + `Counts` in `crates/iris-selftest/src/report.rs` per data-model.md: `SelfTestReport{ verdict, generated_at: DateTime<Utc>, duration_ms: u64, counts, groups }`, `CheckGroup{ category, results, empty_reason: Option<String> }`, counts `{pass,warn,fail,unknown}`. Implement the rollup `fn verdict_of(results) -> AggregateVerdict` (fail>warn/unknown>healthy; empty ⇒ healthy) per data-model.md AggregateVerdict rule.
- [X] T006a Unit-test the rollup in `crates/iris-selftest/tests/report.rs` (all-pass→healthy, any-warn/unknown→warnings, any-fail→failures, empty→healthy).
- [X] T007 [P] Define `CheckTarget` (tagged enum: `Vmta{ehlo_hostname,egress_ip}`, `DkimDomain{domain,selector,configured_public_key}`, `SendingDomain{domain,egress_ips}`, `TlsEndpoint{kind,hostname,cert_path|target_domain}`) and `SelfTestOptions{per_check_timeout,near_expiry,max_concurrency}` in `crates/iris-selftest/src/target.rs` per data-model.md `CheckTarget`/`SelfTestOptions` (defaults: 5s / 30 days / 16).
- [X] T008 [P] Define the `DnsProbe` and `TlsProbe` async traits + `TlsInspection` result in `crates/iris-selftest/src/probe.rs` per data-model.md (DnsProbe: `lookup_ip`,`reverse`,`mx`,`txt`; TlsProbe: `inspect_endpoint`,`inspect_cert_file`; `TlsInspection{chain_trusted,not_after,hostname_matches,issuer,error}` — never raw key bytes).
- [X] T009 Add `Permission::ToolsRead` → `"tools:read"` in `crates/iris-core/src/permission.rs`: enum variant, both directions of the string map, and grant it to the roles that currently receive `DkimRead` (admin + operator); update the permission test in `crates/iris-core/tests/permission.rs`.
- [X] T010 Implement the engine orchestration in `crates/iris-selftest/src/engine.rs`: `async fn run(targets, opts, dns, tls) -> SelfTestReport` that fans checks out concurrently (bounded by `max_concurrency`), wraps each in `tokio::time::timeout(per_check_timeout)` mapping elapsed/errored checks to `unknown`, guarantees every target yields a `CheckResult` (isolation — FR-013/FR-014), groups by category with `empty_reason="nothing to check"` for empty categories (FR-017), tallies counts, sets `generated_at`/`duration_ms`, and rolls up the verdict.

**Checkpoint**: types + engine compile; `cargo test -p iris-selftest` runs the report/rollup tests green. Checks themselves are stubs until US1.

---

## Phase 3: User Story 1 — Run a self-test and read full status on one page (Priority: P1) 🎯 MVP

**Goal**: One click produces a single-page, whole-system status across DNS/DKIM/SPF/TLS for every configured item, with aggregate verdict and per-item detail.

**Independent test**: With ≥1 VMTA, ≥1 enabled DKIM domain, and ≥1 TLS endpoint configured, run the self test and confirm the page shows the aggregate verdict plus a per-item pass/warn/fail/unknown result (with observed value) for each category, covering every configured item.

### Tests (write first — RED)
- [X] T011 [P] [US1] DNS check tests in `crates/iris-selftest/tests/dns_checks.rs` using a fake `DnsProbe`: EHLO A/AAAA present/absent; egress PTR present/absent; FCrDNS match (pass) / mismatch (warn) / no-PTR (fail); MX present/absent. Assert `check_name` values (`ehlo_a`,`egress_ptr`,`ptr_fcrdns`,`mx`) and statuses per data-model.md.
- [X] T012 [P] [US1] DKIM check tests in `crates/iris-selftest/tests/dns_checks.rs` (fake `DnsProbe`): `selector._domainkey` TXT absent → fail; present but `p=` key ≠ configured `DkimDomain.public_key` → fail (mismatch); match → pass. (`check_name` `dkim_txt`,`dkim_key_match`.)
- [X] T013 [P] [US1] SPF check tests in `crates/iris-selftest/tests/dns_checks.rs` (fake `DnsProbe`): no `v=spf1` → fail; one present → pass; two `v=spf1` records → fail (`spf_multi`); egress-ip-authorized best-effort → `spf_authorizes_ip` warn/pass.
- [X] T014 [P] [US1] TLS check tests in `crates/iris-selftest/tests/tls_checks.rs` using a fake `TlsProbe`: trusted+valid→pass; expired→fail; within 30 days→warn; hostname mismatch→fail; untrusted chain→fail with issuer observed. (`check_name` `tls_chain`,`tls_expiry`,`tls_hostname`.)

### Implementation (make GREEN)
- [X] T015 [US1] Implement the DNS checks in `crates/iris-selftest/src/dns.rs` (pure over `DnsProbe`): EHLO A/AAAA, egress PTR, FCrDNS confirmation, MX — emitting `CheckResult`s with observed values + hints per data-model.md. Reuse the MX/TXT patterns from `crates/iris-api/src/handlers/domain_check.rs`.
- [X] T016 [US1] Implement DKIM TXT parsing + configured-key match in `crates/iris-selftest/src/dkim.rs` (parse `v=DKIM1; p=…`, normalize both keys, compare to `DkimDomain.configured_public_key`); wire into `dns.rs`/engine.
- [X] T017 [US1] Implement SPF checks in `crates/iris-selftest/src/dns.rs`: presence, multi-record flag, shallow `ip4:`/`ip6:` egress-IP scan (no recursive include expansion — per research.md §3).
- [X] T018 [US1] Implement the TLS checks in `crates/iris-selftest/src/tls.rs` (pure over `TlsProbe`): chain trust, expiry vs `near_expiry`, hostname match, issuer on untrusted — emitting `CheckResult`s.
- [X] T019 [US1] Implement the live probes in `crates/iris-selftest/src/live.rs`: real `DnsProbe` via `hickory-resolver` `TokioAsyncResolver` (system conf, fallback default) and real `TlsProbe` via `tokio-rustls` + `webpki-roots` (+ x509 parse for `notAfter`/SAN); `inspect_cert_file` reads a listener cert path without a live handshake.
- [X] T020 [US1] Wire the four check families into `engine.rs::run` so each `CheckTarget` variant dispatches to its checks and the report groups them by `CheckCategory`.
- [X] T020a [US1] Engine integration test in `crates/iris-selftest/tests/engine.rs` with mixed fake probes: a full target set produces a report with all four groups populated and a correct aggregate verdict.

### API
- [X] T021 [US1] Write the API contract test in `crates/iris-api/tests/self_test.rs` (or the existing handler-test harness): `POST /api/v1/tools/self-test` with `tools:read` returns `200` + `{data: SelfTestReport}` matching contracts/self-test-api.yaml (verdict, generated_at, counts, groups[*].results[*] with hint when status≠pass).
- [X] T022 [US1] Implement `crates/iris-api/src/handlers/self_test.rs`: require `Permission::ToolsRead`; enumerate active config via repositories — `list_vmtas()` → `CheckTarget::Vmta{ehlo_domain,ip_address}`, enabled `DkimRepo::list()` → `CheckTarget::DkimDomain{domain,selector,public_key}`, `list_listeners()` where `tls_enabled` → `CheckTarget::TlsEndpoint{listener_cert, hostname, tls_cert_path}`, `TlsRepo::list()` where `mode=="require"` → `CheckTarget::TlsEndpoint{egress_require, target_domain}`, and the union of DKIM+EHLO domains → `CheckTarget::SendingDomain`; call `iris_selftest::run(...)` with the live probes; return `{data: report}`.
- [X] T023 [US1] Register the route in `crates/iris-api/src/lib.rs`: `.route("/tools/self-test", post(handlers::self_test::run_self_test))` next to the existing `/domain-check` route.

### Frontend
- [X] T024 [P] [US1] Create `frontend/src/pages/tools/SelfTest.vue`: a "Run self test" action calling `apiFetch<{data: SelfTestReport}>('/tools/self-test', { method: 'POST' })`; render the aggregate verdict, `generated_at`, counts, and per-category groups with per-item `check_name`/status badge/observed/hint. Reuse `PageHeader` and the reactive/busy/error pattern from `frontend/src/pages/domain-safety/DomainCheck.vue`.
- [X] T025 [US1] Add the route `{ path: '/tools/self-test', component: () => import('../pages/tools/SelfTest.vue') }` in `frontend/src/router/index.ts`.
- [X] T026 [US1] Add a new `Tools` section to `frontend/src/components/NavSidebar.vue` with item `{ label: 'Self Test', to: '/tools/self-test', permission: 'tools:read' }`.

**Checkpoint**: US1 independently testable — menu → page → run → full report. MVP complete.

---

## Phase 4: User Story 2 — Resilient, progressive results (Priority: P2)

**Goal**: One slow/dead target never blanks the page; progress + timestamp + empty categories render cleanly.

**Independent test**: Make one VMTA EHLO non-resolvable (or one TLS endpoint unreachable); confirm the run completes, marks that one item fail/unknown, and renders all other items plus a completion timestamp.

- [X] T027 [P] [US2] Engine isolation/timeout test in `crates/iris-selftest/tests/engine.rs`: a fake probe that sleeps past `per_check_timeout` for one target yields `unknown` for only that check while every other target still produces results (SC-003, FR-013/FR-014).
- [X] T028 [P] [US2] Engine empty-category test: a target set missing a whole category yields that `CheckGroup` with `empty_reason = "nothing to check"` and does not drag the verdict to warn/fail (FR-017).
- [X] T029 [US2] Frontend states in `frontend/src/pages/tools/SelfTest.vue`: a running/in-progress indicator while the request is in flight, a completion timestamp on the report, explicit rendering of `unknown` (timeout) results, and `empty_reason` shown as "nothing to check" per category (FR-016/FR-017).
- [X] T030 [US2] Frontend component test in `frontend/` for SelfTest.vue render states (idle, running, report with mixed statuses incl. unknown, empty-category) — e.g. `frontend/src/pages/tools/SelfTest.spec.ts`.
- [X] T031 [US2] Guard against duplicate concurrent runs in `SelfTest.vue` (disable the action while a run is in flight) per FR-018.

**Checkpoint**: US2 adds resilience + progress on top of US1 without changing US1 behavior.

---

## Phase 5: User Story 3 — Extensible, access-controlled Tools area (Priority: P3)

**Goal**: Tools menu is RBAC-gated and structured for future tools.

**Independent test**: A user with `tools:read` sees Tools → Self Test; a user without it does not and cannot run the test; the Tools section tolerates a second (placeholder) item without affecting Self Test.

- [X] T032 [P] [US3] API RBAC contract tests in `crates/iris-api/tests/self_test.rs`: `403` for an authenticated user lacking `tools:read`, `401` unauthenticated (FR-002, SC-006).
- [X] T033 [US3] Confirm NavSidebar permission-filtering hides the Tools section/item for users without `tools:read` (reuse the existing per-item `permission` filtering); add a frontend test asserting visibility by permission.
- [X] T034 [P] [US3] Verify the `Tools` NavSidebar section accepts additional items without structural change (add then remove a commented placeholder, or a unit assertion over the items array) — satisfies FR-019 extensibility.

---

## Phase 6: Polish & Cross-Cutting

- [ ] T035 [P] Ensure `cargo test -p iris-selftest` coverage ≥ 80% (constitution III); add cases for any uncovered branch (parse failures, unparseable egress IP → unknown with hint).
- [X] T036 [P] `cargo fmt` + `cargo clippy --workspace` clean; `cargo build --workspace` green.
- [X] T037 [P] Frontend: `npm run build` + lint clean; SelfTest.vue matches existing page styling.
- [ ] T038 Run the quickstart (specs/006-tools-self-test/quickstart.md) end-to-end against a dev API with seeded config; confirm the acceptance mapping table.
- [X] T039 [P] Update `README`/operator docs with a short "Tools → Self Test" entry; note the `tools:read` permission.

---

## Dependencies & Execution Order

- **Setup (T001–T003)** → **Foundational (T004–T010)** block everything.
- **US1 (T011–T026)** depends on Foundational; tests (T011–T014, T021) precede their impl (T015–T020, T022). MVP ends at T026.
- **US2 (T027–T031)** depends on the engine (T010/T020) + page (T024); independent of US3.
- **US3 (T032–T034)** depends on the handler (T022) + nav (T026); independent of US2.
- **Polish (T035–T039)** last.

## Parallel opportunities
- T004/T005/T006/T007/T008 (distinct type files) in parallel after T001–T002.
- T011/T012/T013/T014 (distinct test cases) in parallel.
- T024 (frontend page) in parallel with backend T015–T020 once the contract (T021) is fixed.
- US2 and US3 can proceed in parallel once US1's handler + page exist.

## MVP scope
User Story 1 (T001–T026) is the shippable MVP: the Tools → Self Test page producing the full
one-page system status. US2 (resilience/progress) and US3 (RBAC/extensibility) are incremental.
