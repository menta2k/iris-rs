# Tasks: kumod Policy Parity & Mass-Mailing Throughput

**Feature**: `004-kumod-policy-parity` | **Spec**: [spec.md](./spec.md) | **Plan**: [plan.md](./plan.md)
**Inputs**: [research.md](./research.md), [data-model.md](./data-model.md), [contracts/](./contracts/),
[quickstart.md](./quickstart.md)

## Format: `[ID] [P?] [Story] Description`

- **[P]**: can run in parallel (different files, no dependency on an incomplete task)
- **[Story]**: US1–US5 (setup/foundational/polish carry no story label)
- TDD per Constitution Principle III: test tasks precede their implementation and MUST be red first.
- Determinism rule (FR-050/051, SC-010): every template block is gated so unconfigured → no output; the
  golden/determinism/lint tests MUST stay green after every story.

## Path Conventions

Workspace crates under `crates/*/src`, their tests under `crates/*/tests`; generated-policy template at
`crates/iris-policy/src/templates/policy.lua.jinja`; binary wiring in `bin/iris/src/main.rs`; live
harnesses under `tests/e2e-mail/` and `tests/e2e-cluster/`.

---

## Phase 1: Setup (Shared Infrastructure)

- [X] T001 Confirm the current branch is `004-kumod-policy-parity` (or create it) and that
  `cargo test -p iris-policy` (golden/determinism/lint) and `cargo build -p iris` are green as a baseline.
- [X] T002 [P] Verify dependency availability for new work (`hmac`, `sha2` for VERP; `redis` streams in
  `iris-redis`) in the relevant `Cargo.toml` files; add only if missing (no version churn otherwise).

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: shared scaffolding every story renders through. MUST complete before Phase 3+.

- [X] T003 Add the resolved feature fields to `ResolvedGlobalSettings` in
  `crates/iris-core/src/snapshot.rs`, each `#[serde(default)]` and defaulting empty/off: VERP, bounce
  domains, egress limits, shaping, egress path tuning, log transport, scan enrichment (per
  data-model.md → **ResolvedGlobalSettings**). No render use yet.
- [X] T004 [P] Add a determinism/golden guard test in `crates/iris-policy/tests/` asserting that a snapshot
  with all new fields at default renders byte-identically to the current golden (locks C1/SC-010 before any
  template edit).
- [X] T005 [P] Scaffold the new config value types in `crates/iris-config/src/global.rs` as immutable
  serde types with constructor validation, per data-model.md: `VerpSettings` (`VerpSettings.hmac_len` range
  8–32; `VerpSettings.default_bounce_domain` required when `enabled`), `BounceDomainMapping`
  (`BounceDomainMapping.from_domain` unique, valid DNS, lowercased), `EgressLimit`
  (`EgressLimit.max_rate` parses to positive rate), `ShapingSettings`/`WarmupEntry`
  (`WarmupEntry.schedule` days ascending+unique), `EgressPathTuning` (each `*_timeout` positive when set),
  `LogTransport` (`LogTransport.mode` enum, `LogTransport.stream` default `iris.mail.events`).
- [X] T006 [P] Write failing validation unit tests in `crates/iris-config/tests/` for every constrained
  field in T005 (reject out-of-range `hmac_len`, duplicate `from_domain`, non-positive `max_rate`,
  non-ascending `WarmupEntry.schedule`, bad `mode`), then make them pass.
- [X] T007 Extend the policy render context + `PolicyService` builders in
  `crates/iris-policy/src/apply.rs` and `render.rs` to inject the new resolved settings, mirroring the
  existing `with_suppression_redis` precedent (builders default to empty/off).
- [X] T008 Wire `bin/iris/src/main.rs` to pass the new config → the `PolicyService` builders and secret
  seeds, mirroring existing `with_log_hook_url` / suppression wiring (no behavior when unconfigured).

**Checkpoint**: config parses+validates, snapshot carries the fields, render context is plumbed, golden
still byte-identical. No feature renders yet.

---

## Phase 3: User Story 1 - Bounces captured and auto-suppressed (Priority: P1) 🎯 MVP

**Goal**: VERP return-path rewrite + bounce-domain acceptance closing the async-bounce → auto-suppress loop.
**Independent test**: force an async bounce → recipient suppressed → resend rejected (quickstart US1).

### Tests for User Story 1 ⚠️ (write first, red)

- [X] T009 [P] [US1] Unit test VERP encode↔verify round-trip and tamper-rejection in
  `crates/iris-core/tests/` : `b+<hmac16>.<msgid>@<domain>` builds and verifies; a tampered `<hmac16>`
  fails verification (SC-002); honor `VerpSettings.hmac_len`.
- [X] T010 [P] [US1] Render test in `crates/iris-policy/tests/` : when `verp.enabled`, the policy rewrites
  the envelope sender for outbound/relay only (guarded by the inbound-route marker) and accepts every
  configured bounce domain, routing `b+...` mail to the catcher; when absent, none of it renders and golden
  holds (contract C3/C8).
- [X] T011 [P] [US1] Unit test bounce correlation in `crates/iris-workers/tests/` : a parsed bounce to a
  valid VERP return-path yields `{msgid, recipient, classification}` and a hard classification feeds the
  suppression pipeline; a forged return-path yields no suppression.

### Implementation for User Story 1

- [X] T012 [US1] Implement VERP encode + constant-time verify in
  `crates/iris-core/src/deliverability.rs`, extending the existing `decode_verp` to the HMAC format
  (research.md D1); keep functions small and typed.
- [X] T013 [US1] Add the VERP template block to `crates/iris-policy/src/templates/policy.lua.jinja` gated on
  `global.verp.*`: envelope rewrite in `smtp_server_message_received` (outbound/relay only) + listener
  acceptance of bounce domains + route `b+...` to the bounce catcher; verify whitespace control keeps the
  default render byte-identical.
- [X] T014 [US1] Align the bounce ingest/correlation in `crates/iris-workers/src/dsn.rs` with the new VERP
  format and feed hard bounces to the suppression pipeline (reuse `classification_suppresses`).
- [X] T015 [US1] VERP secret is an operator-set env var (`IRIS_VERP_SECRET`), not control-plane state
  (FR-008 revised): removed `secret` from `VerpSettings`/`VerpConfig`; kumod reads it via `os.getenv`,
  the `dsn` worker reads it from its own env (`bin/iris/src/main.rs`) to verify authenticators; it is
  never held, rendered, or serialized (secret_safety.rs/feature_gating.rs guard this). Documented in
  `configs/iris.example.yaml` + `docs/policy-parity-004.md`.
- [X] T016 [US1] Add the VERP bounce round-trip scenario to `tests/e2e-mail/run.sh` (inject → force async
  5xx → bounce captured+correlated → recipient suppressed → resend rejected; plus the forged-bounce
  negative). Confirm `cargo test -p iris-policy` still green.

**Checkpoint**: US1 independently testable; SC-001, SC-002 demonstrable.

---

## Phase 4: User Story 2 - Mass campaign at controlled volume (Priority: P1)

**Goal**: cluster-wide throttles, stable egress-source pinning, shaping/warmup, connection limits/timeouts.
**Independent test**: aggregate cap across nodes (not ×N) + one message pinned to one IP across retries.

### Tests for User Story 2 ⚠️ (write first, red)

- [X] T017 [P] [US2] Unit test stable source-pin in `crates/iris-core/tests/` : the hash of a fixed message
  id selects the same source across repeated calls and honors weights; single/unknown pool → unchanged
  (per data-model.md **EgressPoolPinning.pin_source_by_message**).
- [X] T018 [P] [US2] Render test in `crates/iris-policy/tests/` : cluster-wide throttles render ONLY when
  clustering+redis configured; source pin renders only for pools with ≥2 sources; shaping/warmup and path
  tuning render only configured entries, with documented default timeouts emitted as literals (contract C4);
  default render byte-identical.

### Implementation for User Story 2

- [X] T019 [US2] Add the cluster-wide throttle config helper in `crates/iris-redis/src/` (distributed
  throttle wiring) consumed by render; engages only when clustering+redis present (`EgressLimit.cluster_wide`).
- [X] T020 [US2] Implement the stable weighted message-id → source pin in
  `crates/iris-core/src/` (small typed helper) used by the render context.
- [X] T021 [US2] Add the throttle / source-pin / shaping-warmup / path-tuning blocks to
  `policy.lua.jinja`, each gated on its config (research.md D3–D5); verify golden holds.
- [X] T022 [US2] Extend `bin/iris/src/main.rs` wiring for the cluster throttle backend seed (reuse existing
  cluster redis connection; no-op single-node).
- [X] T023 [US2] Add cluster-wide-throttle and egress-pin scenarios to `tests/e2e-cluster/` (aggregate cap ≤
  limit across ≥2 nodes; one message pinned to one IP across ≥3 forced retries; single-node baseline
  unchanged). Confirm policy tests still green.

**Checkpoint**: SC-003, SC-004, SC-005 demonstrable.

---

## Phase 5: User Story 3 - Low-overhead log delivery (Priority: P2)

**Goal**: redis-direct XADD log transport to `iris.mail.events`, selectable; HTTP remains default/fallback.
**Independent test**: with `redis_stream` mode, every event still ingests identically, no per-record HTTP.

### Tests for User Story 3 ⚠️ (write first, red)

- [X] T024 [P] [US3] Render test in `crates/iris-policy/tests/` : `log_transport.mode = redis_stream` emits
  a log hook that XADDs to the configured stream (default `iris.mail.events` per
  **LogTransport.stream**) with the fields the consumer expects; `mode = http` renders the existing hook
  unchanged; default (http) byte-identical (contract C5).
- [X] T025 [P] [US3] Test in `crates/iris-workers/tests/` that the `log-stream` consumer ingests a record
  shaped by the new transport identically to the HTTP path (same fields, same dedupe) — no consumer change
  required (FR-021).

### Implementation for User Story 3

- [X] T026 [US3] Add the redis-direct log-hook block to `policy.lua.jinja` gated on
  `log_transport.mode == 'redis_stream'`, writing to the cluster redis stream (research.md D6); keep the
  HTTP hook as the default branch.
- [X] T027 [US3] Wire `log_transport` selection in `bin/iris/src/main.rs` (reuse the cluster redis
  connection; default `http`).
- [X] T028 [US3] Add a log-transport parity scenario to `tests/e2e-mail` or `tests/e2e-cluster`: enable
  `redis_stream`, send a batch, assert all events land in mail records via the existing consumer and arrive
  directly on the stream (no per-record POST); flipping back to `http` still works.

**Checkpoint**: SC-009 demonstrable; FR-022/023 hold.

---

## Phase 6: User Story 4 - Inbound maildir + webhook delivery (Priority: P2)

**Goal**: real delivery for inbound routes via `get_queue_config` custom_lua (maildir + webhook).
**Independent test**: maildir file written at templated path; webhook POST received with verifiable signature.

### Tests for User Story 4 ⚠️ (write first, red)

- [X] T029 [P] [US4] Render test in `crates/iris-policy/tests/` : a route with
  `action = maildir` renders a `get_queue_config` custom_lua maildir delivery to the templated path
  (`InboundRouteDelivery.maildir_path`, absolute, `0600`/`0700`); a route with `action = webhook` renders a
  webhook POST of `message/rfc822` to `InboundRouteDelivery.webhook_url` with an optional signature header;
  address-match precedence over domain-match (`InboundRouteDelivery.match_kind`, FR-033); no action →
  classification-only unchanged.
- [X] T030 [P] [US4] Config validation test in `crates/iris-config/tests/` : exactly one action's required
  fields present; `maildir_path` absolute; `webhook_url` parses; `webhook_secret_ref` optional
  (data-model.md **InboundRouteDelivery**).

### Implementation for User Story 4

- [X] T031 [US4] Add the inbound-route delivery-action config to `crates/iris-config/src/` and resolve it
  into the snapshot/route model in `crates/iris-core/src/model.rs`.
- [X] T032 [US4] Add the maildir + webhook delivery blocks to `get_queue_config` in `policy.lua.jinja`
  (research.md D7), with address-then-domain lookup precedence; gate so no action → unchanged.
- [X] T033 [US4] Per-route webhook signing secret stored AES-GCM encrypted at rest (migration 0018
  `inbound_routes.webhook_secret`; encrypted at the API boundary, `#[serde(skip)]` on the entity so it
  never serializes; write-only `webhook_secret` request field, preserved on update when omitted) and
  materialized per node by `WebhookSecretMaterializer` (iris-workers) to a `0600` env file kumod reads
  as `IRIS_WEBHOOK_SECRET_<n>`, the index matching the route's position in `inbound_routes` (template
  `loop.index0`). Never rendered/serialized (secret_safety.rs); index alignment pinned by
  `iris-workers/tests/webhook_secret.rs` (FR-032, contract C8).
- [X] T034 [US4] Add maildir + webhook scenarios to `tests/e2e-mail/run.sh` (maildir file at path with
  `0600`; webhook `message/rfc822` POST whose signature verifies; non-2xx → retry; address vs domain
  precedence). Confirm policy tests green.

**Checkpoint**: SC-006, FR-033 demonstrable.

---

## Phase 7: User Story 5 - Richer spam scanning signal (Priority: P3)

**Goal**: spam headers + result-stream rows + strict fail-open, building on existing off/tag/enforce modes.
**Independent test**: delivered message carries X-Spam* headers; one result row written; scanner-down = flows.

### Tests for User Story 5 ⚠️ (write first, red)

- [X] T035 [P] [US5] Render test in `crates/iris-policy/tests/` : a scanning-on route with
  `add_headers` (data-model.md **ScanEnrichment.add_headers**) emits the `X-Spam-Score`/`X-Rspamd-Action`/
  `X-Spam*` header logic per verdict and writes a result row to `ScanEnrichment.result_stream`; any scanner
  error path is fail-open (no reject/drop); scanning off → nothing added (contract C7).
- [X] T036 [P] [US5] Unit test in `crates/iris-rspamd/tests/` : verdict → header mapping and the result-row
  shape `{msgid, action, score, sorted symbols, reason}`; symbol names are sorted deterministically.

### Implementation for User Story 5

- [X] T037 [US5] Add From/Rcpt/Deliver-To probe headers and the verdict→header/result-row mapping in
  `crates/iris-rspamd/src/` (research.md D8).
- [X] T038 [US5] Add the scan-enrichment template logic to `policy.lua.jinja` (headers + result-stream XADD
  + fail-open), gated on route scan config; verify golden holds.
- [X] T039 [US5] Add a scan-enrichment scenario to `tests/e2e-mail/run.sh` (headers present + one result
  row) and a fail-open scenario (rspamd unreachable → message still delivered). Confirm policy tests green.

**Checkpoint**: SC-007, SC-008 demonstrable.

---

## Phase 8: Polish & Cross-Cutting Concerns

- [X] T040 [P] Secret-safety test: grep the rendered policy and the published config snapshot for known
  VERP/webhook secret material → zero matches (SC-011, contract C8), as a `crates/iris-policy/tests/` or
  `crates/iris-secrets/tests/` assertion.
- [X] T041 [P] Update `configs/iris.example.yaml` with commented examples of every new block (all optional,
  all off by default) and document them.
- [X] T042 [P] Update operator docs (VERP/bounce setup, cluster throttles, log transport, inbound delivery,
  scan enrichment) under `docs/`.
- [ ] T043 Run the full gate: `cargo test --workspace`, `cargo clippy --workspace`, `cargo build -p iris`,
  and the determinism/golden/lint suite; confirm the default render is still byte-identical (SC-010) and
  coverage on new non-live code ≥ 80% (Constitution III).
- [ ] T044 [P] Run the live suites `tests/e2e-mail/run.sh` and the relevant `tests/e2e-cluster/*.sh` and
  record pass/fail for SC-001…SC-009.

---

## Dependencies & Execution Order

- **Phase 1 → Phase 2 → Phases 3–7 → Phase 8.** Phase 2 blocks all stories (shared snapshot/config/render
  plumbing).
- **US1 (P1)** is the MVP and should land first; **US2 (P1)** next. **US3/US4 (P2)** and **US5 (P3)** follow.
- Stories are independent after Phase 2: US2–US5 do not depend on US1. US1's e2e consumes the already-shipped
  suppression gate (external dependency, already present).
- Within a story: tests (red) → implementation → e2e. The golden/determinism/lint suite is a gate after
  every story (determinism rule).

## Parallel Opportunities

- Phase 2: T004, T005, T006 are `[P]` (different files) after T003.
- Each story's test tasks are `[P]` with each other (different test files), e.g. T009/T010/T011;
  T017/T018; T024/T025; T029/T030; T035/T036.
- Across stories, after Phase 2, different engineers can take US2, US3, US4, US5 in parallel; only the
  shared `policy.lua.jinja` edits (T013, T021, T026, T032, T038) must be serialized against each other
  since they touch the same file.
- Polish: T040, T041, T042, T044 are `[P]`.

## Implementation Strategy

- **MVP = Phase 1 + Phase 2 + Phase 3 (US1).** Delivers the bounce→suppress loop, the highest-value gap,
  independently shippable and testable.
- **Incremental delivery**: add US2 (throughput), then US3 (log transport), US4 (inbound delivery), US5
  (scan enrichment) — each a complete, gated, independently testable increment that keeps the default
  render byte-identical.
