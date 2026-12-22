# Original Go `iris` — mail-routing E2E/integration test analysis

> Read-only analysis of the **original Go** `iris` project (the KumoMTA control
> plane that `iris-rs` is a Rust rewrite of). Produced to seed `M1–M4`
> mail-routing scenarios in `iris-rs/tests/e2e-cluster`. All file paths below
> are relative to the **original Go repo**, not `iris-rs`.

---

## (a) Original repo: path + how it was confirmed

- **Canonical source**: `github.com/menta2k/iris` (referenced from
  `iris-rs/docs/migration-from-go.md` line 4 and
  `iris-rs/specs/001-kumomta-control-plane/research.md` line 4, "the original Go
  `menta2k/iris` (cloned for analysis)").
- **On this machine**: the previously-cloned copy was **no longer on disk** at
  analysis time. Searched exhaustively: `/home/sko/projects/iris` (gone — only a
  stale Claude history dir `/home/sko/.claude/projects/-home-sko-projects-iris/`
  remains, containing just `memory/`), `/home/sko/go/src`, `/home/sko/projects/*`,
  `/mnt /opt /tmp /srv`, and content greps for `kumomta`/`mailclass` in `*.go`.
  No live Go `iris` tree exists locally.
- **Resolution**: re-cloned fresh (read-only) for analysis to
  `/tmp/claude-1000/s/187287488196/scratchpad/go-iris-clone/iris`
  (`git clone --depth 1 https://github.com/menta2k/iris.git`).
  - Commit analysed: **`4bfa83360d45735708f6bd8df4c53d380e8216a2`**
    (2026-07-10, "Merge pull request #9 from menta2k/monitor").
  - This scratchpad clone is ephemeral; re-clone if it is gone.
- **Confirmed it is the right project** via `README.md` ("Iris is an
  administration UI and control plane for KumoMTA"), `backend/go.mod`
  (`module github.com/menta2k/iris/backend`, go 1.25.0), the architecture diagram
  (Vue SPA → Go/Kratos API → renders `iris_generated.lua` → KumoMTA/kumod;
  TimescaleDB + Redis Streams for logs), and mail-routing domain code: VMTAs,
  weighted VMTA groups (pools), routing rules by mailclass/recipient/sender-IP,
  DKIM, suppression, bounce/DSN/DMARC/FBL.

---

## (b) Inventory of E2E / integration tests relevant to mail routing

### The live E2E suite — `backend/tests/e2e/` (the real deliverable to port)

Opt-in suite (build tag `//go:build e2e`, gated at runtime by `IRIS_E2E=1`).
Each test renders an iris `ConfigSnapshot` → real KumoMTA policy
(`iris_generated.lua`) → loads it into a **real `kumod` container** → injects
mail through the real reception path → asserts kumod's observable behaviour.

| File | Test(s) | Mail-routing concern |
|------|---------|----------------------|
| `routing_test.go` | `TestRoutingByMailclass` | **Mailclass → VMTA pinning** (core M-scenario) |
| `bounce_test.go` | `TestAsyncHardBounceSuppresses`, `TestInboundDSNSuppresses` | 5xx bounce → `bounce_records` + auto-suppress; inbound DSN catcher pipeline |
| `bounce_features_test.go` | `TestVERPEnvelopeRewrite`, `TestBounceClassificationE2E` | VERP return-path rewrite; IANA bounce classification persisted |
| `feedback_test.go` | `TestFeedbackReportAutoSuppresses`, `TestFeedbackAwaitingForwards` | ARF (RFC 5965) FBL parse → `feedback_reports` + suppress; awaiting-approval forward |
| `dkim_test.go` | `TestDKIMSigning` | DKIM-Signature emitted + cryptographically verifies |
| `logging_test.go` | `TestLoggingToMailRecords` | Reception+Delivery land in `mail_records` via Redis log hook |
| `rspamd_test.go` | `TestRspamdEnforce` | Inbound scan: enforce reject spam at reception, deliver ham with scan headers |
| `require_tls_test.go` | `TestRequireTLSRejectsCleartextDelivery` | Require-TLS policy blocks cleartext delivery; logged as non-sent |
| `policy_load_test.go` | `TestGeneratedPolicyLoadsInKumod` | L1 gate: full representative policy passes `kumod --validate` |
| `harness.go` | — | `representativeSnapshot()`, `requireE2E`, `requireDocker`, `kumoImage()` |
| `rig.go` | — | kumod+sink orchestration, `inject*`, `programBounce`, `sinkMessages`, resolver shim |
| `cmd/sink/main.go` | — | stdlib SMTP sink: records EHLO/MAIL FROM/RCPT/DATA, programmable 4xx/5xx |
| `cmd/inject/main.go` | — | stdlib SMTP injector sidecar |
| `cmd/rspamdstub/main.go` | — | fake rspamd `/checkv2` (recipient contains "spam" → reject/score 15) |

### Supporting integration/contract tests (DB-gated, no kumod) — relevant to the persistence/counter side

| File | Test(s) | Concern |
|------|---------|---------|
| `backend/tests/integration/logstream_test.go` | `TestLogStreamIngestion` | Reception/Delivery/Bounce log JSON → `mail_records` + `bounce_records` |
| `backend/tests/integration/dashboard_stats_test.go` | `TestDashboardSummaryAggregates`, `TestDeliveryStatsCountsDistinctDeferrals` | **Dashboard/summary counter assertions** |
| `backend/tests/integration/mail_ops_test.go` | `TestQueueSnapshotUpsertAndList`, `TestServiceControlSingleActive` | Queue snapshot + service control |
| `backend/tests/integration/feedback_test.go` | — | FBL persistence (DB layer) |
| `backend/tests/contract/classification_flow_test.go` | `TestMailRecordClassificationRoundTrip` | Subject-classification label survives biz→proto boundary in `ListMailRecords` |
| `backend/internal/server/injection_live_test.go` | `TestInjectionServerLive` | **Injection API** (GreenArrow payload over real socket, auth) |
| `backend/internal/server/injection_test.go` | — | Injection handler unit/contract |
| `backend/internal/biz/routing_test.go` | — | Routing-rule selection logic (unit) |

---

## (c) Per-scenario breakdown (setup → action → assertions)

### M1. Mailclass → VMTA routing — `TestRoutingByMailclass` (`routing_test.go`)
- **Setup**: `routingSnapshot()` — one inbound listener, two VMTAs with distinct
  EHLO names (`bulk.egress.test`, `promo.egress.test`), two mailclass routing
  rules matching header `X-Mail-Class` = `bulk` → `v-bulk`, `promo` → `v-promo`.
  `startRig` renders the policy, boots kumod with a fixed IP, and a resolver shim
  points `sink.test` MX at the sink container.
- **Action**: inject two messages to `user@sink.test`, one tagged
  `X-Mail-Class: bulk`, one `X-Mail-Class: promo`.
- **Assertions**: the sink records each delivery's EHLO; expects ≥1 delivery via
  `bulk.egress.test` and ≥1 via `promo.egress.test`. The EHLO at the sink is the
  proof of which VMTA won the route — exercises the generated
  `classify_mail`/`select_pool`/`get_egress_pool`/`get_egress_source` chain in
  the live reception/delivery path.

### M2a. Async hard bounce → suppress — `TestAsyncHardBounceSuppresses` (`bounce_test.go`)
- **Setup**: needs dev DB+Redis (`IRIS_TEST_DSN`/`IRIS_TEST_REDIS`). Connects DB,
  migrates, opens Redis streams. `routingSnapshot`. Starts a real
  `worker.NewLogStreamWorker` (nil policy = default auto-suppress hard bounces)
  on stream `iris.mail.events.e2e`.
- **Action**: `programBounce("hardbounce@sink.test", "rcpt", 550, "5.1.1 user
  unknown")` on the sink, then inject to that recipient.
- **Assertions**: poll until a `bounce_records` row exists for the recipient with
  `SMTPStatus` starting "5", **and** `safetyRepo.IsSuppressed(recipient)` is true.

### M2b. Inbound DSN catcher → suppress — `TestInboundDSNSuppresses` (`bounce_test.go`)
- **Setup**: `snap.BounceDomain = "bounce.test"` enables the DSN pipeline. Starts
  `worker.NewDSNWorker` on `biz.DSNStreamName`.
- **Action**: inject to `dsn-victim@bounce.test` (caught by the DSN catcher, no
  external delivery; reception hook → `DSN_TRACKER` queue → `make.dsn_xadd`
  custom_lua queue XADDs onto the DSN stream).
- **Assertions**: a `bounce_records` row with `BounceType == "dsn"` for the
  recipient **and** the recipient is suppressed.

### M2c. VERP envelope rewrite — `TestVERPEnvelopeRewrite` (`bounce_features_test.go`)
- **Setup**: `snap.BounceDomain` + `snap.BounceVerpSecret`.
- **Action**: inject `newsletter@sender.test` → `user@sink.test`.
- **Assertions**: the sink's recorded MAIL FROM parses via
  `biz.ParseBounceVERP(secret, from)` with a verifying signature, is rooted at
  `@bounce.e2e.test`, and carries a non-empty message id.

### M2d. Bounce classification — `TestBounceClassificationE2E` (`bounce_features_test.go`)
- **Setup**: DB+Redis; `snap.BounceClassifierFile =
  /opt/kumomta/share/bounce_classifier/iana.toml`; `LogStreamWorker`.
- **Action**: sink rejects `classify-victim@sink.test` with 550; inject.
- **Assertions**: a `bounce_records` row for the recipient gets a non-empty
  `Classification` (kumod's IANA classifier output), persisted by the worker.

### M3a. FBL/ARF auto-suppress — `TestFeedbackReportAutoSuppresses` (`feedback_test.go`)
- **Setup**: DB+Redis; `snap.FBLEndpoints = [{Domain: fbl.test,
  FeedbackAddress: fbl@fbl.test, Status: FBLApproved}]` → kumod `log_arf` parses
  ARF at that domain; `LogStreamWorker`.
- **Action**: `injectFull` a full RFC 5965 `multipart/report;
  report-type=feedback-report` ARF (helper `arfReport`) from
  `complaints@provider.test` to `fbl@fbl.test`, naming complainant
  `angry-user@subscriber.test`.
- **Assertions**: a `feedback_reports` row for the complainant **and** the
  complainant is auto-suppressed.

### M3b. FBL awaiting-approval forward — `TestFeedbackAwaitingForwards` (`feedback_test.go`)
- **Setup**: FBL endpoint with `ForwardAddress: approver@sink.test`, status
  `FBLAwaitingApproval` (no DB needed).
- **Action**: inject a confirmation mail to `fbl@fbl.test`.
- **Assertions**: the sink receives a message whose recipient was rewritten to
  `approver@sink.test` (forwarded, not ARF-parsed/dropped).

### M4a. Logging → mail_records — `TestLoggingToMailRecords` (`logging_test.go`)
- **Setup**: DB+Redis; `routingSnapshot` (log hook targets the stream);
  `LogStreamWorker` started **before** inject so the consumer group exists.
- **Action**: inject `log-probe@sink.test`, `X-Mail-Class: bulk`.
- **Assertions**: poll `ListMailRecords` until both a `biz.MailReceived`
  (Reception) and a `biz.MailSent` (Delivery) row exist for the recipient.

### M4b. Require-TLS rejects cleartext — `TestRequireTLSRejectsCleartextDelivery` (`require_tls_test.go`)
- **Setup**: two subtests. Control (no policy) proves sink accepts cleartext.
  Enforced subtest adds a `TLSPolicy{Domain: sink.test, Mode: TLSModeRequired}`;
  wires log pipeline if DB+Redis present.
- **Action**: inject to `secure@sink.test`; sink speaks plain SMTP (no STARTTLS).
- **Assertions**: hard proof — sink stays empty after 15s; and (when DB present)
  a non-sent status (`MailDeferred`/`MailBounced`/`MailFailed`) is recorded and
  `MailSent` is never produced.

### Inbound spam enforcement — `TestRspamdEnforce` (`rspamd_test.go`)
- **Setup**: `startRspamdStub` (fake `/checkv2`), `RspamdMode: enforce`,
  `HostedDomains: [sink.test]` + a recipient-domain route to a VMTA.
- **Action**: inject `spam@sink.test` (expect reject) and `ham@sink.test`.
- **Assertions**: spam injection fails with `550` and never reaches the sink; ham
  is delivered with `X-Spam-Score` + `X-Rspamd-Action` headers prepended.

### Full-surface policy load — `TestGeneratedPolicyLoadsInKumod` (`policy_load_test.go`)
- **Setup**: `representativeSnapshot()` — the maximal config (3 listeners;
  active/draining/disabled VMTAs; weighted group; mailclass + recipient +
  sender-IP routing rules incl. `AssignMailclass`; inbound webhook routes;
  ready/needs-attention DKIM; suppressions; rspamd enforce; Redis log hook;
  bounce/DSN/VERP; retry schedule).
- **Action**: render → `kumod --validate` in a real container.
- **Assertions**: exit 0 and no "error" in output — catches gopher-lua-lint vs.
  real-kumod divergences.

### Counter/summary assertions (integration, DB-only)
- `TestDashboardSummaryAggregates` seeds queue+mail+audit rows →
  `DashboardRepo.Summary` → asserts `QueuedMessages==15`,
  `RecentMailEvents==1`, `RecentAuditEvents==1`.
- `TestDeliveryStatsCountsDistinctDeferrals` → asserts `Deferred==2` counting
  **distinct messages, not attempts**.
- `TestLogStreamIngestion` feeds raw Reception/Delivery/Bounce JSON onto Redis →
  asserts `mail_records` has `MailReceived`/`MailSent`/`MailBounced` and a
  `bounce_records` row is created from the Bounce event.

### Injection API — `TestInjectionServerLive` (`internal/server/injection_live_test.go`)
- Starts the dedicated injection listener on a real port, POSTs a GreenArrow
  payload over a real socket through the real `GreenArrowInjectUsecase` + a stub
  injector; asserts auth (valid creds succeed) and health endpoint.

---

## (d) Test infrastructure / harness

- **Language/runner**: Go `testing`; `make test-e2e` runs
  `IRIS_E2E=1 go test -tags e2e -p 1 -v -count=1 ./tests/e2e/...` (serial, `-p 1`
  — the rig uses fixed container names/IPs and a shared Docker network).
- **Gating**: `//go:build e2e` tag + `requireE2E` (`IRIS_E2E=1`) +
  `requireDocker` (docker CLI on PATH). DB-backed tests additionally need
  `IRIS_TEST_DSN` + `IRIS_TEST_REDIS` and otherwise `t.Skip`.
- **Real MTA**: pulls `ghcr.io/kumocorp/kumomta:latest` (override
  `IRIS_E2E_KUMO_IMAGE`) and runs `kumod --policy /policy/init.lua`.
- **Docker orchestration** (`rig.go`, shells out to the `docker` CLI — no
  testcontainers/dockertest):
  - Dedicated network `iris-e2e` with explicit subnet `172.31.71.0/24` so kumod
    gets a **fixed IP `172.31.71.50`** (listener bind + egress + injector target;
    subnet is a trusted relay host in the generated policy).
  - The dev-compose `iris-redis` container is `network connect`-ed onto the rig
    net so kumod's log hook reaches Redis; the worker reads the same Redis via a
    host-published port.
  - **Resolver shim** (`rig.shim()`): harness-only `init.lua` calls
    `kumo.dns.configure_resolver` with inline `.test` zones (`sink.test` MX → sink
    IP; `iris-redis` A → redis IP) then `dofile('/policy/iris_generated.lua')`.
    No DNS server; delivery is deterministic. The generated policy owns
    `kumo.on('init')`.
  - Policy + shaping sidecars (`iris-base.toml`, `iris-warmup.toml`,
    `iris-automation.toml`) written to a widened (0755) temp dir mounted at
    `/policy:ro`; `ShapingDir` pinned to `/policy`.
- **Stub MTA endpoints** — three stdlib-only Go binaries cross-compiled
  (`CGO_ENABLED=0 GOOS=linux GOARCH=amd64`) and mounted into a stock `alpine`:
  - **sink** (`cmd/sink`): minimal SMTP server that records
    `{EHLO, MailFrom, Rcpts, Data}` per message, plus an HTTP control API on
    `:8025` (host port `18025`): `GET /messages`, `POST /behavior` (program a
    per-recipient 4xx/5xx at `rcpt` or `data` stage), `POST /reset`,
    `GET /healthz`. EHLO is the routing oracle.
  - **inject** (`cmd/inject`): one-shot SMTP client sidecar (`-addr -from -to
    -header -body`) hitting kumod's `:2525` listener.
  - **rspamdstub** (`cmd/rspamdstub`): fake `/checkv2`; recipient containing
    "spam" → `{"action":"reject","score":15}`, else `{"action":"no action",
    "score":0.5}`.
- **DB/Redis workers under test**: the real `worker.LogStreamWorker` and
  `worker.DSNWorker` consume the same streams kumod feeds, and the real
  `MailOpsRepo`/`DomainSafetyRepo` back the assertions.
- **Polling**: `waitForSink(n, timeout)`, `waitReady()` (waits for kumod log
  "initialization complete"), and DB poll loops with ~40s deadlines.
- **Safety**: all domains/IPs are RFC 2606 / RFC 5737 reserved
  (`example.com`, `*.test`, `203.0.113.0/24`, `198.51.100.0/24`).

---

## (e) Mail-routing E2E scenarios worth porting to `iris-rs` (seed `tests/e2e-cluster`, M1–M4)

Target dir confirmed present: `iris-rs/tests/e2e-cluster/`.

1. **M1 — Mailclass → VMTA pinning** (from `TestRoutingByMailclass`). Two VMTAs
   with distinct EHLO; inject `X-Mail-Class: bulk` and `promo`; assert the
   EHLO/egress source at a capturing sink proves each class took its own VMTA.
   *Highest-value core routing test.* Extend with the original's other match
   types: **recipient-domain** route, **sender-IP** route, and a sender-IP rule
   that `AssignMailclass` (all present in `representativeSnapshot`), plus
   **weighted VMTA group (pool)** distribution.
2. **M2 — Bounce/DSN/VERP lifecycle** (from `bounce_test.go` +
   `bounce_features_test.go`):
   - async hard bounce (sink 550) → `bounce_records` + auto-suppress;
   - inbound DSN catcher at the bounce domain → `dsn` bounce + suppress;
   - VERP return-path rewrite (parse+verify signature, rooted at bounce domain);
   - IANA bounce classification persisted on the bounce record.
3. **M3 — Feedback/ARF (FBL)** (from `feedback_test.go`): approved endpoint
   parses ARF → `feedback_reports` + auto-suppress complainant; awaiting-approval
   endpoint forwards to the human approver mailbox instead of parsing.
4. **M4 — Logging/observability + policy correctness** (from `logging_test.go`,
   `policy_load_test.go`, and the integration counter tests):
   - Reception + Delivery land in mail records via the Redis log stream;
   - full representative policy validates in a real kumod (`--validate` gate);
   - dashboard/summary counters aggregate correctly (queued totals, recent
     events, **distinct-message** deferral counting), and the
     subject-classification label survives to the API response.
5. **Cross-cutting policy enforcement to carry over**: require-TLS blocks
   cleartext delivery (sink stays empty + non-sent log), and rspamd enforce-mode
   rejects spam at reception while delivering ham with scan headers.

**Harness primitives to reproduce in `iris-rs`** (the reusable scaffolding that
makes M1–M4 possible): (a) a capturing SMTP **sink** that records EHLO + envelope
+ DATA and can be programmed to return 4xx/5xx per recipient/stage; (b) an SMTP
**injector**; (c) a fake **rspamd `/checkv2`**; (d) a **resolver shim** that maps
`*.test` MX/A to containers so delivery is DNS-free and deterministic; (e) a
fixed-IP kumod container on a dedicated subnet trusted as a relay host; (f) the
real log-stream/DSN workers + repos consuming the same Redis the MTA feeds, so
assertions read the persisted `mail_records`/`bounce_records`/`feedback_reports`.
The routing oracle is always the **EHLO announced to the sink**, never log
scraping.
