# iris-rs Architecture

iris-rs is a **control plane** for KumoMTA, not an MTA. It (a) lets operators
configure kumod through a REST API + Vue UI, compiles that configuration into a
deterministic, lint-gated Lua policy and applies it with reload-vs-restart
detection, and (b) ingests KumoMTA's structured logs from Redis Streams into
TimescaleDB to power the logs/bounces/feedback/DMARC/dashboard views.

## Crate workspace (Principle VI: many small crates)

| Crate | Responsibility |
|-------|----------------|
| `iris-core` | Domain types, permissions, errors, repository traits, `ConfigSnapshot`, notifier |
| `iris-config` | Process config (YAML + env overrides) |
| `iris-secrets` | AES-GCM `Cipher` for secrets at rest + DKIM key generation |
| `iris-db` | sqlx repositories + migrations (Postgres/TimescaleDB) |
| `iris-redis` | Streams consumer groups + suppression cache |
| `iris-policy` | Typed snapshot → minijinja Lua render + full_moon lint + dual checksums |
| `iris-simulator` | Runs a generated policy for a described message in a Lua sandbox |
| `iris-mta` | kumod adapter (`MtaAdapter`) + stub |
| `iris-rspamd` | rspamd client + stub |
| `iris-acme` | Certificate issuance/renewal (`CertificateManager`) + stub |
| `iris-monitoring` | IMAP/POP3 mailbox fetchers + placement probes |
| `iris-llm` | Optional LLM analysis (graceful absence) |
| `iris-auth` | Argon2id, TOTP, signed stateless sessions, RBAC |
| `iris-api` | axum REST + RBAC extractor + SSE + handlers |
| `iris-workers` | Supervised Redis-stream consumers + periodic maintenance |
| `iris-testkit` | Per-test schema harness |
| `bin/iris` | Wires everything together |

## Request path

HTTP → axum router → `AuthUser` extractor (validates session, loads permissions)
→ handler calls a `Services` repository/trait → `{ data, meta }` envelope.
RBAC is enforced server-side on every gated handler via `require(Permission)`.

## Policy pipeline (Principle V)

`ConfigSnapshot` (sorted) → `render` (minijinja) → `lint` (full_moon parse gate)
→ dual SHA-256 checksums (full + init-block). An invalid policy is never applied.
A full-checksum change reloads; an init-block change restarts.

## Workers

Supervised, restart-on-panic loops: log-stream, dsn (bounces and DMARC reports), rspamd-ingest,
service-control, acme-renewer, monitoring, alerts (check, send), sending addresses (blocklists and
DNS, warm-up), and periodic maintenance (retention/sysmon/classification). Each ingestor is a pure, unit-tested
unit wrapped by a stream loop.

## Stub mode

`StubMta`, `StubFetcher`, `StubCertManager`, `StubNotifier`, and the rspamd stub
let the whole system run with no live MTA, mailbox, CA, SMTP relay, or scanner —
the default for local dev and tests.
