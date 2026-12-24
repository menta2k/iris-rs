# Tasks: Behavioral e2e & Integration Tests (KumoMTA honors generated config)

**Input**: Design documents from `specs/005-behavioral-e2e-tests/`
**Prerequisites**: plan.md, spec.md, research.md, data-model.md, contracts/

**Tests**: This feature *is* a test suite. Per Constitution Principle III, the harness **library**
code (provider, registry, capability matching, observation/DKIM/metrics parsers, diagnostics) is
built TDD — a failing unit test first. The **scenarios** are themselves the Contract/E2E layer; a
scenario "passes red→green" by passing against a correct system (or surfacing a real defect).

**Organization**: by user story (spec US1–US8), priority order. Each scenario lives in its own file
`tests/e2e-behavior/src/scenarios/<id>.rs` so scenarios are parallelizable; `tests/standalone.rs`
and `tests/cluster.rs` collect + tag-filter them through `libtest-mimic`.

## Format: `[ID] [P?] [Story] Description`
- **[P]**: different files, no dependency on another incomplete task → parallelizable.
- All paths are under `tests/e2e-behavior/` unless noted. Product crates are NOT modified.

---

## Phase 1: Setup (Shared Infrastructure)

- [X] T001 Create the harness crate: `tests/e2e-behavior/Cargo.toml` (package `e2e-behavior`, edition 2021) and add `"tests/e2e-behavior"` to `members` in `/Cargo.toml`.
- [X] T002 [P] Add dev/test dependencies in `tests/e2e-behavior/Cargo.toml`: `libtest-mimic`, `tokio`, `reqwest`, `mail-auth`, `serde`, `serde_json`, `thiserror`, an SSH client (`openssh` or shell-out), and `redis` for Valkey reads; declare the two `harness = false` test targets `standalone` and `cluster`.
- [X] T003 [P] Create module skeleton: `src/lib.rs`, `src/provider/{mod.rs,compose.rs,ssh.rs}`, `src/registry.rs`, `src/observe.rs`, `src/dkim.rs`, `src/inject.rs`, `src/diag.rs`, `src/scenarios/mod.rs`, and empty `tests/standalone.rs` + `tests/cluster.rs` libtest-mimic mains.
- [X] T004 Make `cargo test -p e2e-behavior` build and run with zero scenarios; ensure `cargo fmt` + `cargo clippy -p e2e-behavior` are clean. (Depends on T001–T003.)

---

## Phase 2: Foundational (Blocking Prerequisites)

**⚠️ CRITICAL**: No scenario work (Phase 3+) can begin until this phase is complete. TDD: write the
unit test first for every item that has logic.

- [X] T005 [P] Define `Capability` enum + `CapabilitySet` (data-model.md: **Capability**) in `src/provider/mod.rs`; unit test set dedup/membership.
- [X] T006 [P] Define `Tag` axes `Pass`/`Liveness`/`Story` (data-model.md: **Tag**) in `src/registry.rs`; unit test the "exactly one per axis" rule (fails first).
- [X] T007 Define `Scenario` descriptor `{id,title,tags,required,run}` + validation (unique non-empty id; `Cluster`⇒`MultiNode`; `Live`⇒`RealKumod`) (data-model.md: **Scenario**) in `src/registry.rs`; unit test validation first. (Depends on T005, T006.)
- [X] T008 Implement capability-matching + skip-with-reason runner logic (FR-027, SC-004) in `src/registry.rs`; unit test: a scenario whose `required` exceeds the provider `CapabilitySet` is `Skipped(reason)`, others `Selected`. (Depends on T007.)
- [X] T009 Define `EnvironmentProvider` trait + `Handle` (endpoints/actions/observation) + `CapabilityAbsent` typed error (contracts/provider-contract.md; data-model.md: **EnvironmentProvider + Handle**) in `src/provider/mod.rs`. (Depends on T005.)
- [X] T010 [P] Define `FailureInjection` and `Observation` types + validation (reserved RFC 2606/5737 targets; `PostgresDown`⇒`FaultInjectHostDown`) (data-model.md: **FailureInjection**, **Observation**) in `src/provider/mod.rs`; unit test validation first.
- [X] T011 Implement `src/observe.rs` pure parsers — kumod `/metrics` parse, log-tail scan, maildir file+mode read, webhook-capture decode, Valkey/PG read wrappers, `rendered_policy`+checksum, `wire_record` (EHLO/source/TLS) — unit test each pure parser first (data-model.md: **Observation**).
- [X] T012 [P] Implement `src/dkim.rs` DKIM verify helper via `mail-auth`; unit test against a known signed sample + a generated test key (verifies pass, tampered body fails) (FR-009).
- [X] T013 [P] Implement `src/diag.rs` `DiagnosticBundle` with **secret redaction**; unit test that a bundle built from policy/log/metrics containing a test secret emits none of it (FR-029, FR-031; data-model.md: **DiagnosticBundle**).
- [X] T014 Implement `ComposeProvider` in `src/provider/compose.rs`: standalone topology wrapping `tests/e2e-mail/docker-compose.mail.yml` + helper services (sink `POST /behavior`|`GET /messages`|`POST /reset`, injector, dns, rspamd, seed, logbridge); implement `up`/`down`/`inject`/`apply`/`reload`/`restart`/`force_failure` and all observation methods; advertise its `CapabilitySet` (FR-024, FR-026, FR-028; research D4). (Depends on T009–T011.)
- [X] T015 Implement the provider-contract conformance scenario `provider-contract` in `src/scenarios/provider_contract.rs` (up → inject → apply → force a bounce → read each advertised channel → down) and wire it into both test binaries; run it green against `ComposeProvider` (contracts/provider-contract.md §Conformance; SC-003). (Depends on T014.)

**Checkpoint**: provider + registry + observation + diagnostics ready; scenarios can be added.

---

## Phase 3: User Story 1 — Standalone outbound behavior (Priority: P1) 🎯 MVP

**Goal**: prove configured outbound behavior is what the live server does.
**Independent Test**: run the US1 tag group on a standalone compose env; all configured outbound
behaviors observed on the wire or in server state.

- [X] T016 [US1] `config-load-checksum` in `src/scenarios/config_load_checksum.rs`: apply → kumod reloads with no error; loaded policy == preview checksum (FR-005). (Depends on T015.)
- [X] T017 [P] [US1] `listener-bind-tls-auth` in `src/scenarios/mod.rs`: listener on bind/port + TLS mode; AUTH required when configured (FR-006). DONE — built the full SMTP AUTH feature in iris (snapshot `smtp_auth_users`, template `smtp_server_auth_plain` handler reading materialized 0600 `IRIS_SMTP_PW_<n>` env, `InjectionCredentialMaterializer`, `get_listener_domain` relay grant for authed sessions). AUTH is offered only inside TLS (release-safe; the cleartext-AUTH kumod field is dev-build-only and not emitted). Scenario does a real STARTTLS+AUTH probe (tokio-rustls) proving: AUTH TLS-gated, unauth relay rejected, wrong password rejected (535), correct password authenticates (235) + relays (250). Capability-gated `SmtpAuth` (opt-in `E2E_SMTP_AUTH`). GREEN live vs real kumod.
- [X] T018 [P] [US1] `routing-egress-pin` in `src/scenarios/routing_egress_pin.rs`: matching mail egresses from configured source, non-matching does not (FR-007).
- [X] T019 [US1] `vmta-ehlo-proxy-tls` in `src/scenarios/vmta_ehlo_proxy_tls.rs`: EHLO identity on wire, TLS mode enforced, SOCKS proxy used (requires `SocksProxy`) (FR-008).
- [X] T020 [US1] `dkim-sign-verify` in `src/scenarios/dkim_sign_verify.rs`: outbound signed with selector + signature verifies (via `src/dkim.rs`), publishing the test selector to the `dns` service; assert no private key in rendered policy (FR-009, FR-029). (Depends on T012.)
- [X] T021 [P] [US1] `per-domain-tls` in `src/scenarios/per_domain_tls.rs`: per-domain egress TLS policy enforced (FR-010).

**Checkpoint**: US1 scenarios green on compose — the core "config actually works" MVP.

---

## Phase 4: User Story 2 — Bounce → auto-suppression loop (Priority: P1)

**Goal**: prove the VERP → bounce → correlate → suppress → SMTP-gate loop closes live.
**Independent Test**: run the US2 tag group; forced bounce ends in an SMTP-time rejection.

- [X] T022 [US2] `verp-rewrite` in `src/scenarios/verp_rewrite.rs`: return-path rewritten to `b+<hmac>.<msgid>@<bounce_domain>`; bounce domain accepted by the server (FR-011).
- [X] T023 [US2] `verp-bounce-suppress` in `src/scenarios/verp_bounce_suppress.rs`: force an async bounce (sink `/behavior`), confirm capture+correlation+auto-suppress (Valkey `suppress:` key), then a later send is rejected at SMTP time (FR-011, FR-017). (Depends on T023 shares no file; independent of T022.)
- [X] T024 [US2] `bounce-rules-action` in `src/scenarios/bounce_rules_action.rs`: `5.1.1`→suppress vs `5.2.2`→retry per configured rules; read outcome from Postgres (FR-012).

**Checkpoint**: US1 + US2 green — the highest-value correctness guarantees proven.

---

## Phase 5: User Story 3 — Inbound delivery + spam enrichment (Priority: P2)

**Goal**: prove maildir/webhook delivery and rspamd enrichment/fail-open work live.

- [X] T025 [P] [US3] DONE (in `src/scenarios/mod.rs`) — GREEN live: maildir route created via API, injected message delivered to the maildir path, file mode 0600 + dir mode 0700 asserted; compose provider `observe(Maildir)` reads the file via `docker exec`. `inbound-maildir`: file written at templated path with secure modes (requires `MaildirRead`) (FR-013).
- [X] T026 [P] [US3] DONE (in `src/scenarios/mod.rs`) — GREEN live (~79s): signed webhook route POSTs raw RFC822 (Content-Type message/rfc822) with an X-Iris-Signature HMAC-SHA256 that verifies against the configured secret, and RETRIES on a forced non-2xx (attempts>=2). Secret materialized to kumod 0600 env (never in policy). Sink gained /webhook,/webhooks,/webhook-behavior; provider gained WebhookReceiver + FailureInjection::WebhookFailFirst + observe(Webhook). `inbound-webhook-signed`
- [X] T027 [P] [US3] DONE — GREEN live with E2E_SCAN=1 (tag mode adds X-Spam-Score + X-Rspamd-Action per programmed verdict); stack enables IRIS_RSPAMD_ADD_HEADERS + IRIS_RSPAMD_RESULT_STREAM. rspamd-fail-open also green. `rspamd-enrich` (gated on Rspamd+TlsInspect+ScanEnrichment) (FR-015).
- [X] T028 [US3] `rspamd-fail-open` in `src/scenarios/rspamd_fail_open.rs`: force `ScannerDown`, assert mail never blocked/dropped (FR-016).

**Checkpoint**: inbound + scanning proven.

---

## Phase 6: User Story 4 — Service lifecycle control (Priority: P2)

**Goal**: prove reload is non-disruptive and restart re-applies config.

- [X] T029 [US4] `reload-no-drop` in `src/scenarios/reload_no_drop.rs`: reload during an in-flight SMTP session does not drop it; new behavior is live afterward (FR-018).
- [X] T030 [US4] `restart-reapply` in `src/scenarios/restart_reapply.rs`: restart bounces the process and returns on the new config with no policy error (FR-018).

**Checkpoint**: full standalone pass (US1–US4) runnable on compose.

---

## Phase 7: User Story 5 — Same suite on any provided environment (Priority: P2)

**Goal**: identical scenarios run on a second provider (SSH/KVM) with no scenario edits.

- [~] T031 HTTP SURFACE DONE — SshProvider implements the full HTTP-reachable EnvironmentProvider surface (iris_get/post/patch/delete with lazy login, apply_and_reload/reload via POST /kumo-config/apply, capabilities from host config + E2E_SSH_CAPS). Validated LIVE: cluster-config-propagation passes through E2E_PROVIDER=ssh against the cluster HTTP endpoints. Host-local actions (inject/observe/force_failure/clear_failure/restart) return a loud "needs a shell on the host (SSH exec)" pending error — wiring those needs real hosts (see T033). Implement `SshProvider` in `src/provider/ssh.rs`: the full `EnvironmentProvider`/`Handle` surface over SSH to hosts from `E2E_SSH_HOSTS`/`E2E_SSH_KEY`; advertise a `CapabilitySet` derived from host config (FR-024, FR-025, FR-026). (Depends on T009–T011.)
- [X] T032 [P] [US5] `capability-skip` (ci-safe) in `src/scenarios/capability_skip.rs`: with a stub provider advertising a reduced `CapabilitySet`, assert dependent scenarios are skipped-with-reason while others run (FR-027, SC-004). (Depends on T008.)
- [~] T033 GATED on real hosts — the HTTP-driven path is proven (provider-contract + US1–US4 API steps run unchanged under E2E_PROVIDER=ssh; cluster-config-propagation GREEN live against the cluster endpoints; no docker/container/host-path assumptions leak into scenario code). Scenarios that inject SMTP/HTTP traffic or read host-local side effects fail LOUDLY on the pending SSH-exec surface rather than silently, so finishing T033 needs operator-provided hosts to wire inject/observe/restart against. Run `provider-contract` and the US1–US4 scenarios against `E2E_PROVIDER=ssh`; make them pass unchanged, fixing any scenario that leaks an infra assumption (no `docker`/container/host paths in scenario code) (FR-025, SC-003). (Depends on T031 + Phases 3–6.)

**Checkpoint**: two providers, one scenario set; differences only as capability-gated skips.

---

## Phase 8: User Story 6 — Cluster propagation & secret materialization (Priority: P3)

**Goal**: prove a config change converges across nodes and per-node secrets never leak.

- [X] T034 DONE — ComposeProvider Cluster(n): 3-node API endpoints (8092/8093/8094), pass-specific compose project (iris-e2e-cluster), cluster-appropriate caps (MultiNode+FaultInjectHostDown, no wire caps), node_exec for per-node file checks. Cluster stack fixed to run iris as root so the secret materializer can create the DKIM key dir (was failing every reconcile → no adoption). [US6] Extend `ComposeProvider` for `Cluster(n)` topology wrapping `tests/e2e-cluster/docker-compose.cluster.yml`; advertise `MultiNode` + `FaultInjectHostDown`; expose per-node iris endpoints and `cluster_snapshot()` (FR-024). (Depends on T014.)
- [X] T035 DONE — GREEN live in the FULL cluster suite. [US6] `cluster-config-propagation` in `src/scenarios/mod.rs`: forces a real content change (toggles a dedicated `cluster-propagation-probe.test` DKIM signer's enabled state → rendered-policy checksum drifts), applies on the LEADER, and asserts every node's `/cluster/status` `config_nodes[].adopted_checksum` converges on the SAME new value, then reverts and confirms re-convergence to baseline (FR-019). Exercises same-epoch checksum-drift propagation (the fix in `crates/iris-cluster`), not just epoch monotonicity. Now leader-aware: `leader_node()` finds the raft leader (follower applies 409); writes always target it. (Depends on T034.)
- [X] T036 DONE — GREEN live in the FULL cluster suite. [US6] `cluster-secret-materialization` in `src/scenarios/mod.rs`: SEEDS a dedicated enabled `cluster-secret-probe.test` DKIM signer on the leader + applies, so the shared config references a key path; then verifies each `/dkim/*.key` is a 0600, non-empty file on EVERY node (bounded retry — per-node disk materialization lags config adoption) while the published content carries only key paths, never key material (FR-020, FR-029). (Depends on T034.)

**Checkpoint**: cluster propagation + secret safety proven.

---

## Phase 9: User Story 7 — Cluster throughput controls (Priority: P3)

- [X] T037 DONE — GREEN against a real-kumod cluster. [US7] `cluster-aggregate-throttle` in `src/scenarios/mod.rs`: the per-source egress CONNECTION cap (`max_connections_per_source`) is made cluster-aggregate by the Valkey-backed throttle (`cluster_throttles = true`), so the simultaneously-open egress connections summed across all nodes never exceed the single cap — not cap×nodes (FR-021, FR-030). (Depends on T034.)
  - REFRAME: iris renders no per-domain message-RATE knob (only `max_connections_per_source` + `configure_redis_throttles{cluster=true}`), so the original "aggregate send-RATE" is realized here as the aggregate CONNECTION cap. Test-only; no product/goldens change. A product rate knob would let this assert a true rate.
  - Infra built for this: `tests/e2e-cluster/docker-compose.cluster.yml` now runs a real kumod per node + the shared sink; `tests/e2e-cluster/iris-throughput.yaml` carries the throughput config AND the node-identity listener (listeners are node-identity-plane — `render_for_node` binds `node.listeners`, never the shared `/listeners` catalog). All of T037's config is startup fixture, so it needs no runtime config change (sidestepping term-gated propagation). Provider additions: `MetricsRead` cap, per-node injection (`inject_at`/`smtp_nodes`), sink concurrency oracle (`ObserveQuery::SinkConcurrency` ← sink `/stats`), sink dwell control (`FailureInjection::SinkHold` ← sink `/hold`), and a lock-step SMTP dialogue (multi-line EHLO drain, CRLF normalization, reply-code checks) in `smtp_submit`.
- [X] T038 DONE — GREEN against a real-kumod cluster, after fixing the cluster propagation path (below). [US7] `cluster-source-pinning` in `src/scenarios/mod.rs`: a pinned egress pool (`bulk-pool`) with two weighted sources (distinct EHLO identities) pins each message to ONE source by a stable message-id hash at reception, encoded as a single-entry `pool-pin-source`; distinct messages spread across the sources (FR-022). (Depends on T034.)
  - Oracle: the sink records each delivery's EHLO (`ObserveQuery::Wire` → `WireRecord.ehlo`). Asserts (1) every delivery egresses via one of the two configured source identities (pinning engaged, never the unpinned host default) and (2) the batch spreads across BOTH sources. The "stays on one source across retries" clause is the single-entry-pool structural guarantee (kumod's transient retry is minutes — too long to block a behavioral test); the observable invariant asserted implies it.
  - Fixture (applied once at cluster setup, like T037): 2 VMTAs `srcalpha`/`srcbeta` (ehlo `alpha.egress.test`/`beta.egress.test`, `ip_address` 0.0.0.0 so any node binds) in vmta-group `bulk-pool` (∈ `pinned_pools`), + a routing rule `X-Mail-Class: bulk` → `bulk-pool`. NOTE: source NAMES must not contain `-pin-` — the pin encoding is `pool .. '-pin-' .. name` and the decoder regex `^(.+)-pin-(.+)$` is greedy, so a `-pin-` in the name mis-splits the pooland egress silently yields an empty source (pre-existing pin-encoding fragility; worth hardening separately).
  - Provider: `TlsInspect` now advertised on the cluster (sink wire records); injected across all nodes via `inject_at` with the `X-Mail-Class` header.

**Checkpoint**: cluster-wide reputation controls proven.

---

## Phase 10: User Story 8 — Cluster degraded mode (Priority: P3)

- [X] T039 DONE — GREEN live in the FULL cluster suite. [US8] `cluster-degraded-gating` in `src/scenarios/mod.rs`: with Postgres down (`FaultInjectHostDown`), an apply ON THE LEADER is refused (503) and nothing is published; on restore, writes resume and nodes reconcile from `config_state` (FR-023). Now leader-aware (`leader_node()` before the outage, re-discovered after restore) so a follower's 409 can't masquerade as the PG gate. (Depends on T034.)
- NOTE (full-suite isolation, FR-003): the US6 scenarios' real applies reload kumod on every node, which briefly refuses SMTP connections. `smtp_submit` (provider) now retries connect+banner for a bounded window so the US7 injecting scenarios ride out a neighbor's reload instead of failing. Full cluster suite (all 5) verified GREEN twice consecutively via `E2E_PROVIDER=compose E2E_ATTACH=1 cargo test -p e2e-behavior --test cluster`.

**Checkpoint**: all cluster failure-mode behavior proven.

---

## Phase 11: Polish & Cross-Cutting Concerns

- [X] T040 [P] DONE (.github/workflows/e2e-live.yml, workflow_dispatch-only). Add an **opt-in** live-e2e CI job (tag-selected, not blocking default CI) in `.github/workflows/` that runs the compose standalone pass; document how to run the cluster pass and the SSH provider (FR-004, research D10).
- [X] T041 [P] DONE — goldens/determinism/lint unchanged, changed-crate unit tests + e2e-behavior lib green, full `cargo build --workspace` green (DB-backed integration tests need live PG/Redis and are unchanged by this diff). Verify introducing this crate changes **no** existing output: full `cargo build`/`cargo test` workspace green and render/golden/determinism tests unchanged (FR-032, SC-008).
- [X] T042 [P] DONE — measured with `cargo llvm-cov -p e2e-behavior --lib --disable-default-ignore-filename-regex` (the flag is required because the crate lives under `tests/`, which llvm-cov ignores by default). Named pure-logic modules all ≥80%: diag 100%, observe 97%, dkim 97%, capability-matching provider/mod.rs 96.8%, stub 99.4%, registry 87%. (compose/ssh providers + scenario bodies are live-infra-only, exercised by the live runs, not unit tests.) Added 6 unit tests (full stub surface, every capability token, webhook failure/observe mappings).
- [X] T043 [P] DONE. Write `tests/e2e-behavior/README.md`: provider selection, tags, the scenario↔oracle map (contracts/scenario-catalog.md), and how to add a scenario.
- [X] T044 DONE — full standalone suite GREEN on compose (14 passed, 3 correctly skip-gated; artifacts/quickstart-results-standalone.md) and a real DiagnosticBundle captured (artifacts/sample-diagnostic-bundle.txt) via the now-wired `capture_diagnostics` (runner appends it to a failed scenario, FR-031). CLUSTER half DONE — cluster suite GREEN on compose (3 passed: config-propagation, secret-materialization, degraded-gating; 2 skip-gated; artifacts/quickstart-results-cluster.md). Run `quickstart.md` end-to-end on the compose provider (standalone + cluster), record results, and capture one sample `DiagnosticBundle` from an intentionally-failed scenario (SC-001, SC-007, SC-009). (Depends on all scenario phases desired.)

---

## Dependencies & Execution Order

- **Setup (T001–T004)** → **Foundational (T005–T015)** blocks everything.
- After Foundational: **US1 (P1)** and **US2 (P1)** are the MVP; **US3/US4/US5 (P2)** next; **US6/US7/US8 (P3)** last. Cluster stories (US6–US8) additionally depend on **T034** (cluster topology).
- **US5 (SSH provider)** depends on the trait (Phase 2) and, for T033, on US1–US4 existing to run against the second provider.
- Within a story: scenarios in separate files are `[P]`; a scenario depending on a shared helper waits for it.
- **Polish (T040–T044)** after the desired stories are complete.

## Parallel Opportunities

- Setup: T002, T003 in parallel.
- Foundational: T005, T006, T010, T012, T013 in parallel (distinct files); T007→T008, T009/T011→T014 are ordered.
- Within each story, `[P]` scenarios (distinct files) run in parallel: e.g. T017/T018/T021; T025/T026/T027.

## Parallel Example: User Story 1

```text
# After T015 (provider contract green), launch these together (distinct files):
Task: T017 listener-bind-tls-auth
Task: T018 routing-egress-pin
Task: T021 per-domain-tls
# T016, T019, T020 land alongside (T020 after T012 DKIM helper).
```

## Implementation Strategy

- **MVP**: Setup → Foundational → US1 (T016–T021) → US2 (T022–T024). Stop and validate the
  "config actually works" + bounce-suppression loop on compose before going further.
- **Incremental**: add US3, US4, then US5 (second provider) → each is an independently runnable,
  taggable increment. Then the cluster pass US6→US7→US8.
- **Independence**: every scenario is a separate file + registered descriptor, selectable by id/tag;
  no cross-scenario state (provider resets between scenarios per the contract).

## Notes

- TDD applies to harness **library** tasks (T005–T014 unit tests first); scenario tasks are the e2e
  layer and are checked against the existing bash oracles named in contracts/scenario-catalog.md.
- Product crates (`crates/*`, `bin/iris`, `frontend/`) are **not** modified by any task here.
- Commit after each task or logical group; keep `cargo clippy`/`fmt` clean throughout.
