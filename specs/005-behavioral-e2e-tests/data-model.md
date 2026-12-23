# Phase 1 Data Model: Behavioral e2e & Integration Tests

These are the in-harness types (not persisted storage). They define the contract between scenarios,
providers, and the runner. All are immutable value types constructed up front (Principle II).

## Capability (enum)

A named facility a scenario may require and a provider may advertise. Matching a scenario's required
set against a provider's advertised set decides run-vs-skip (FR-027).

Fields / variants (initial set; extendable):
- `RealKumod` — a live KumoMTA process is present.
- `Valkey` — a reachable Valkey/Redis the harness can read.
- `Postgres` — a reachable Postgres/TimescaleDB the harness can read.
- `Rspamd` — a reachable rspamd scanner.
- `ControllableSink` — an SMTP sink supporting forced per-recipient failures and message capture.
- `SocksProxy` — a SOCKS5 proxy on the egress path.
- `WebhookReceiver` — an HTTP receiver that captures inbound webhook POSTs.
- `MaildirRead` — the harness can read delivered maildir files.
- `MetricsRead` — kumod `/metrics` is reachable.
- `LogRead` — kumod logs are readable.
- `MultiNode` — ≥3 iris/kumod nodes with shared Postgres/Valkey (cluster pass).
- `FaultInjectHostDown` — the provider can take a backing service (e.g. Postgres) down and back up.

**Validation**: capability set is a deduplicated set; unknown capabilities are a compile error
(closed enum). A scenario with an empty required set is `ci-safe`-eligible.

## Tag (enum)

Classification used for filtering (FR-004, SC-005). Orthogonal axes:
- `Pass`: `Standalone` | `Cluster`.
- `Liveness`: `Live` | `CiSafe`.
- `Story`: `US1`..`US8` (traceability to spec user stories).

**Validation**: every Scenario MUST carry exactly one `Pass`, one `Liveness`, and one `Story` tag.

## Scenario (descriptor)

One behavioral check.

Fields:
- `id`: stable slug (e.g. `verp-bounce-suppress`). Unique across the suite.
- `title`: human description.
- `tags`: `Tag` set (exactly one per axis, as above).
- `required`: `Capability` set.
- `run`: an async function `fn(&Handle) -> ScenarioResult` that configures, injects, observes, asserts.

**Validation**: `id` unique and non-empty; `required` references only known capabilities; a `Cluster`
scenario MUST require `MultiNode`; a `Live` scenario MUST require at least `RealKumod`.

**State transitions (per run)**: `Selected → (capabilities satisfied ? Running : Skipped(reason))`;
`Running → Passed | Failed(diagnostic)`.

## EnvironmentProvider + Handle

- **Provider**: constructs/destroys an environment and advertises a `CapabilitySet`. Selected by
  `E2E_PROVIDER`. Impls: `ComposeProvider`, `SshProvider`.
- **Handle**: a live environment's addressable surface returned by `up()`:
  - `endpoints`: iris API base URL(s) (one, or per-node for cluster), SMTP inject address, HTTP
    inject URL, webhook receiver URL.
  - `capabilities`: the `CapabilitySet` actually available for this handle.
  - action methods: `inject(message, auth)`, `apply()`, `reload()`, `restart()`, `force_failure(spec)`.
  - observation methods: `read_maildir(path)`, `webhook_captures()`, `kumod_log()`, `metrics()`,
    `valkey_get(key)`, `pg_query(sql)`, `rendered_policy()`, `cluster_snapshot()`.

**Validation**: `up()` is idempotent per scenario and MUST pair with `down()` even on failure
(FR-003 clean teardown). Observation methods return typed results or a typed "capability absent"
error that the runner converts into a skip, never a hard failure (FR-027).

## FailureInjection (spec)

A controlled fault a scenario triggers.
Fields: `kind` (`BounceAtRcpt` | `BounceAtData` | `ScannerDown` | `PostgresDown` | `ForceRetry`),
`target` (recipient/domain/node as applicable), `code`/`message` (for forced SMTP responses).

**Validation**: targets MUST use RFC 2606/5737 reserved names/addresses (matches the sink's rule);
`PostgresDown` requires `FaultInjectHostDown`.

## Observation

A single reading evaluated by an assertion.
Variants: `WireRecord` (EHLO name, source IP, TLS used, at the sink), `DeliveredFile` (path, mode,
bytes), `WebhookCapture` (headers incl. signature, body, status returned), `Header` (name/value on a
delivered message), `LogLine`, `MetricValue` (name → number), `ValkeyKey` (exists/value),
`PgRow` (columns), `RenderedPolicy` (text + checksum), `ClusterSnapshot` (bytes).

**Validation**: reading an unavailable channel yields the capability-absent error → skip.

## DiagnosticBundle

Captured on scenario failure (FR-031).
Fields: `scenario_id`, `rendered_policy` (redacted of secrets), `kumod_logs` (tail), `metrics`
(snapshot), `timestamp`, optional `extra` (e.g. sink messages). Secrets MUST be redacted (FR-029).

**Validation**: a `Failed` result MUST carry a bundle; a bundle MUST NOT contain plaintext secret
material.

## Relationships

- A `Scenario` requires a `Capability` set; a `Provider` advertises a `CapabilitySet`; the runner
  matches them to decide run/skip.
- A running `Scenario` uses a `Handle` to apply config, trigger `FailureInjection`, and gather
  `Observation`s; on failure it emits a `DiagnosticBundle`.
- Every `Scenario` maps to one spec `Story` (US1–US8) for traceability (SC-002).
