# Phase 0 Research: iris-rs

All decisions below resolve the Technical Context and the explicit research tasks from the plan. The
authoritative behavioral reference is the original Go `menta2k/iris` (cloned for analysis). Format per
item: **Decision / Rationale / Alternatives considered**.

## 1. Policy-engine approach (the deferred decision)

**Decision**: **Approach A — render Lua from a typed `ConfigSnapshot` through a template engine
(`minijinja`), gated by a Lua parse/lint check, with deterministic ordering and dual checksums (full +
init-block).** Not raw string concatenation (the original's fragility), and not Approach B (static Lua
reading runtime data).

**Rationale (ties to Constitution Principle V)**:
- **Deterministic**: a typed snapshot + templates with explicitly sorted collections yields byte-identical
  output for identical input; we hash the output (e.g. SHA-256) for the preview checksum, and hash the
  rendered `kumo.on('init')` block separately for the reload-vs-restart decision — exactly the original's
  model (it keeps `Checksum` + `InitChecksum`).
- **Lint-gated**: the original lints by loading the rendered source in a sandboxed `gopher-lua` VM
  (syntax only, no execution). The Rust equivalent is `full_moon` (pure-Rust Lua parser) and/or
  `mlua` `load()` without `exec` — same guarantee, catches escaping/rendering defects before apply. An
  invalid policy is flagged, never written (FR-019).
- **Previewable & reload/restart-aware**: a preview endpoint returns content + checksum + lint issues;
  apply compares init-block checksums to pick reload vs restart and falls back to reload + a
  "manual restart required" flag when no restart hook is configured (FR-021).
- **Why not fragile string building**: templates separate structure from data, keep each callback block
  readable, and make escaping centralized — the explicit fix the user asked for.
- **Why not Approach B (static Lua + runtime data)**: it moves policy logic into hand-written Lua that
  reads JSON/HTTP/Redis at runtime. That weakens determinism (behavior depends on runtime fetch state),
  complicates preview ("what will kumod actually do?" is no longer a pure function of the snapshot),
  and splits the source of truth between Rust and Lua. It also diverges more from the original's
  observable behavior. It remains a documented fallback if a specific callback proves infeasible to
  template.

**Hybrid note**: Templating does not forbid small, fixed Lua helpers embedded as static includes (e.g. a
VERP-decode helper). The *configuration-derived* parts are templated from the typed snapshot; invariant
helper logic may be static Lua concatenated in a fixed position (still inside the determinism + lint
gate). This keeps complex logic in reviewed Lua without sacrificing Principle V.

**Alternatives considered**: `askama` (compile-time templates) — rejected in favor of `minijinja`
because policy templates benefit from runtime flexibility and simpler iteration, and `minijinja` has no
build-step coupling; raw `format!` string building — rejected (the fragility being replaced).

## 2. KumoMTA policy callbacks, HTTP API, reload/restart semantics

**Decision**: Render the same callback surface the original emits — `kumo.on('init')` (listeners, spool,
bounce classifier, the Redis `log_hook`), `get_listener_domain`, `smtp_server_message_received`
(DSN/DMARC/FBL capture, inbound-route dispatch, optional rspamd, suppression check, VERP rewrite, DKIM
signing, mailclass classification, egress-pool selection), `get_queue_config`, `get_egress_pool`,
`get_egress_path_config`. Apply writes the file to `kumomta.config_path` (whose `init.lua` is a symlink
to it) and triggers reload or restart via the configured `reload_command`/`reload_url` or
`restart_command`/`restart_url`. `iris-mta` abstracts this behind a trait with an in-memory stub.

**Rationale**: This is the contract the running `kumod` expects; reproducing the callbacks is required
for parity. Reload re-evaluates runtime callbacks live; `kumo.on('init')` only runs at process start, so
init-block changes need a restart — detected by the separate init checksum.

**Alternatives considered**: driving kumod purely over its HTTP admin API without a generated policy —
rejected; the policy file is how KumoMTA is configured and how the log hook is installed.

## 3. TimescaleDB hypertables + continuous aggregates from Rust

**Decision**: Use `sqlx` (Postgres driver) with raw SQL migrations. Config entities are ordinary tables;
events (`mail_records`, `bounce_records`, `dmarc_*`, `rspamd_filter_results`, `audit_entries`) are
TimescaleDB hypertables created via `create_hypertable(...)` in migrations; dashboard rollups use
continuous aggregates + refresh policies. Retention uses TimescaleDB chunk compression/drop driven by the
retention worker and manual runs.

**Rationale**: `sqlx` gives compile-time-checked queries, async, and migration embedding without an ORM
abstraction that would obscure Timescale-specific DDL. The original uses the same storage model; keeping
it preserves the dashboard's continuous-aggregate performance.

**Alternatives considered**: `sea-orm`/`diesel` — rejected for the event/hypertable + Timescale DDL
surface where hand-written SQL is clearer and migrations must contain Timescale functions anyway.

## 4. Redis Streams consumer-group patterns in Rust

**Decision**: Use the `redis` crate (async, `tokio` connection manager). Each ingest worker is a consumer
group reader (`XREADGROUP` with a per-process `consumer_name` from config), `XACK` after durable persist,
and periodic `XAUTOCLAIM`/pending-entry reclaim for crashed consumers to guarantee at-least-once without
loss. In-process command queues (`iris.queue.commands`, `iris.service.commands`) use the same mechanism.
The suppression list is a Redis write-through cache (per-entry TTL) with the DB as durable mirror.

**Rationale**: Mirrors the original's stream/worker/consumer-group design (Architecture doc's stream
table). At-least-once + idempotent persist (dedupe on KumoMTA record id) satisfies SC-006 (no loss, no
double-count on redelivery).

**Alternatives considered**: Redis pub/sub — rejected (no durability/replay); a dedicated queue (NATS,
Kafka) — rejected (adds infra the original didn't need and breaks parity of the deployment surface).

## 5. Signed stateless sessions + TOTP MFA

**Decision**: Password hashing with `argon2` (argon2id). Session is a signed, stateless token (PASETO v4
local via `rusty_paseto`, or HS256 JWT via `jsonwebtoken`) carrying user id, roles/permissions snapshot,
MFA-completed flag, and expiry (configurable TTL). TOTP via `totp-rs` (enroll → QR/secret, confirm,
disable). The signing secret comes from config/env and startup fails fast if absent (unless dev-bypass).

**Rationale**: Stateless signed sessions reproduce the original's "signed stateless sessions"; argon2id is
the current password-hashing standard; `totp-rs` covers RFC 6238. Secret stored encrypted / sourced from
env, never logged.

**Alternatives considered**: server-side session store in Redis — rejected to match the original's
stateless model (and avoid a session-store dependency); bcrypt — rejected in favor of argon2id.

## 6. ACME (DNS-01 + HTTP-01) Rust libraries

**Decision**: `instant-acme` (async ACME client) + `rustls`/`rcgen` for key/CSR handling. HTTP-01 served
by a small axum responder bound per `IRIS_ACME_HTTP_BIND` (the `acme-challenge` worker). DNS-01 via a
provider registry trait (one impl per supported provider, mirroring the original's
`internal/acmedns` registry). Issued PEMs mirrored to `IRIS_ACME_CERT_DIR`; the `acme-renewer` worker
renews before `acme_renew_before`.

**Rationale**: `instant-acme` is the maintained async option and supports both challenge types; a provider
trait preserves the original's pluggable DNS-01 provider model.

**Alternatives considered**: `acme2`/`acme-lib` — less maintained/async; shelling out to certbot/lego —
rejected (loses in-process control and the provider registry parity).

## 7. IMAP/POP3 clients for inbox monitoring

**Decision**: `async-imap` (+ `async-native-tls`/`rustls`) for IMAP; a POP3 client crate (or a thin
hand-rolled POP3 over TLS, as the surface is tiny) for POP3. Mailbox passwords stored via `iris-secrets`
(AES-GCM), decrypted only in-memory at fetch time. Reconcile/schedule/fetch cadence from the
`IRIS_MONITORING_*` env knobs + Global Settings.

**Rationale**: Covers the original's seed-mailbox fetchers (`internal/mailbox/imap.go`, `pop3.go`). TLS +
encrypted-at-rest credentials satisfy FR-034/FR-046.

**Alternatives considered**: synchronous `imap` crate — rejected (blocks the async runtime); a single
protocol — rejected (original supports both IMAP and POP3).

## 8. Deterministic rendering + checksum strategy

**Decision**: The `ConfigSnapshot` sorts every collection by a stable key before rendering (e.g. domains
alphabetically, VMTAs by name, rules by (priority, id)). Rendering is a pure function of the snapshot.
Compute SHA-256 over the full rendered bytes (`Checksum`) and over the rendered init block
(`InitChecksum`). Store both plus the applied content so the UI can diff pending vs running and detect
drift (FR-022).

**Rationale**: Determinism is required for reproducible checksums and meaningful previews/diffs (SC-003);
the dual checksum is exactly how the original decides reload vs restart.

**Alternatives considered**: hashing the snapshot instead of the output — rejected; the output bytes are
what kumod loads and what the operator previews, so the checksum must be over the output.

## 9. Stub-mode design

**Decision**: `iris-mta` and `iris-rspamd` each expose a trait with a real (HTTP/CLI) impl and an
in-memory stub impl, selected by `kumomta.stub` / `rspamd.stub` (default true). The MTA stub records the
"applied" policy + checksum in memory and returns a success summary; the rspamd stub returns a benign
verdict. Workers and the suppression cache run against a real Redis + Postgres even in stub mode (dev
compose provides them), so the full ingest/observe path is testable without a live MTA.

**Rationale**: Reproduces the original's stub defaults (FR-047, SC-008) and makes CI/e2e possible without
KumoMTA/rspamd.

**Alternatives considered**: mocking at the HTTP layer only — rejected; a trait boundary is cleaner and
lets stub mode exercise the same call sites.

## 10. REST API shape, validation, OpenAPI

**Decision**: axum handlers grouped by domain; `utoipa` derives the OpenAPI document from handler/DTO
annotations (single source of truth), served at `/openapi.json` + a docs UI. A consistent response
envelope and error model (typed `DomainError` → HTTP status + code, including `PERMISSION_DENIED` → 403).
Boundary validation with `validator`/`garde` on request DTOs. The frontend generates its TypeScript client
from the OpenAPI document. RBAC enforced in a tower middleware/extractor that loads the session and checks
the route's required permission before the handler runs.

**Rationale**: Satisfies Principle IV and FR-049; codegen keeps frontend and backend in lockstep without
the original's gRPC/buf toolchain.

**Alternatives considered**: hand-written OpenAPI YAML — rejected (drifts from code); keeping gRPC+gateway
(`tonic` + a gateway) — rejected per the fixed decision (no native gRPC; REST redesigned).

## 11. Background-worker supervision

**Decision**: A supervisor spawns each worker as a Tokio task wrapped so a panic/err is logged to the
worker-error log and the task is restarted with backoff, without bringing down the process. Workers:
`log-stream`, `dsn`, `dmarc`, `rspamd-ingest`, `service-control`, `acme-challenge`, `acme-renewer`,
`retention`, `sysmon`, `warmup`, `classification`, `monitoring`, `errlog-flush`.

**Rationale**: Matches the original's "supervised, restart on panic" model (Architecture doc) and SC-009.

**Alternatives considered**: separate OS processes per worker — rejected (the original runs them in-process
and deployment parity matters).

## Open items for implementation (non-blocking)

- Exact rspamd enforce-mode action semantics and DMARC attachment edge cases: confirm against the original
  during the relevant tasks.
- Choice between PASETO vs JWT and `full_moon` vs `mlua` for lint is finalized at first implementation of
  `iris-auth` / `iris-policy`; both options above satisfy the gates.
- Prometheus query set for each dashboard panel: port the original's queries during the dashboard tasks.
