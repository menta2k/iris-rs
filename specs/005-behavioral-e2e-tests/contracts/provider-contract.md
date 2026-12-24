# Contract: EnvironmentProvider

The interface every environment implementation MUST satisfy so the identical scenarios run against
it unchanged (FR-024–FR-027). Expressed here as a language-agnostic contract; the Rust form is a
`trait` in `tests/e2e-behavior/src/provider/mod.rs`.

## Lifecycle

- `capabilities() -> CapabilitySet`
  - MUST return the facilities this provider can offer **before** an environment is up (used to
    pre-skip scenarios the provider can never satisfy).
- `up(topology) -> Handle`
  - `topology` is `Standalone` or `Cluster(n)`.
  - MUST bring up iris + kumod + the required dependencies and return a `Handle` once the iris API
    answers health and kumod is accepting connections.
  - MUST be safe to call once per scenario (or once per scenario group with reset between — see
    isolation). MUST fail fast with a typed error if it cannot satisfy the requested topology.
- `down(handle)`
  - MUST tear the environment down and release all resources, and MUST run even when the scenario
    failed or panicked (FR-003). After `down`, an immediate re-`up` MUST yield a clean environment.

## Handle — endpoints

- `iris_api()` → base URL (standalone) or `iris_api_nodes()` → per-node base URLs (cluster).
- `smtp_inject()` → host:port to submit mail.
- `http_inject()` → URL for the HTTP injection endpoint.
- `webhook_url()` → URL a webhook route can target that this provider captures (needs
  `WebhookReceiver`).

## Handle — actions

- `inject(message, auth?) -> InjectOutcome` — submit a message; return accepted/queued id.
- `apply() -> ApplyOutcome` — call iris config apply; return checksum + reload-vs-restart signal.
- `reload()` / `restart()` — trigger the respective service-control path.
- `force_failure(FailureInjection)` — program a forced bounce/response, scanner outage, Postgres
  outage, or retry forcing. `ScannerDown`/`PostgresDown` require the matching capability.

## Handle — observation (each returns a typed value OR a `CapabilityAbsent` error → skip)

- `read_maildir(path) -> DeliveredFile` (needs `MaildirRead`)
- `webhook_captures() -> [WebhookCapture]` (needs `WebhookReceiver`)
- `kumod_log() -> LogText` (needs `LogRead`)
- `metrics() -> MetricSet` (needs `MetricsRead`)
- `valkey_get(key) -> Option<Value>` (needs `Valkey`)
- `pg_query(sql) -> Rows` (needs `Postgres`)
- `rendered_policy() -> {text, checksum}` — the policy kumod actually loaded.
- `cluster_snapshot() -> bytes` (needs `MultiNode`) — the published `config_state` snapshot.
- `wire_record(recipient) -> WireRecord` — EHLO name, source IP, TLS used, as seen by the sink
  (needs `ControllableSink`).

## Guarantees the runner relies on

1. **Capability honesty**: a provider MUST NOT advertise a capability it cannot serve; a scenario
   requiring an unadvertised capability MUST be skipped with a recorded reason, never run or hard-
   failed (FR-027, SC-004).
2. **No infra leakage**: scenarios call only `Handle` methods; nothing in a scenario names Docker,
   SSH, container names, or host paths (FR-025). Provider-specific wiring lives only in the provider
   impl.
3. **Isolation**: between scenarios the provider resets mutable state (sink messages/behaviors,
   suppression keys it created, test routes) so there is no cross-scenario leakage (FR-003).
4. **Determinism**: observation methods support an explicit wait/poll with a caller-supplied window;
   no implicit sleeps baked into assertions (FR-030).
5. **Secret safety**: `rendered_policy()`, `cluster_snapshot()`, `kumod_log()` outputs fed into a
   `DiagnosticBundle` MUST be redacted of secret material by the harness before persistence (FR-029).

## Conformance

A provider is conformant iff the **provider contract test** passes against it: a fixed mini-suite
that brings the environment up, exercises each advertised capability once (inject, apply, force a
bounce, read each observation channel), and tears down cleanly. `ComposeProvider` MUST pass it;
`SshProvider` MUST pass it for the capabilities it advertises (SC-003). This test is itself tagged
and runs per provider via `E2E_PROVIDER`.
