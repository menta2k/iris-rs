# Quickstart & Validation: iris-rs

A run/validation guide proving the feature works end-to-end in **stub mode** (no live KumoMTA or rspamd
required). Implementation details live in `tasks.md`; this document is how you confirm the system behaves.

## Prerequisites

- Rust (stable, per `rust-toolchain.toml`) + `cargo`
- Node 20+ and pnpm (frontend)
- Docker + Docker Compose (dev storage)
- `cargo-llvm-cov` for coverage (`cargo install cargo-llvm-cov`)

## 1. Start storage (TimescaleDB + Redis)

```sh
docker compose -f deploy/compose/docker-compose.yml up -d
# Brings up TimescaleDB (Postgres) and Redis for the event bus + suppression cache.
```

## 2. Run the backend (stub mode, migrations on start)

```sh
export IRIS_DATABASE_DSN="postgres://iris:iris@localhost:5432/iris?sslmode=disable"
export IRIS_REDIS_ADDR="localhost:6379"
export IRIS_SESSION_SECRET="$(openssl rand -hex 32)"
export IRIS_MONITORING_KEY="$(openssl rand -hex 32)"   # AES-GCM key for stored secrets
export IRIS_BOOTSTRAP_ADMIN_EMAIL="admin@example.com"
export IRIS_BOOTSTRAP_ADMIN_PASSWORD="a-long-dev-password"
cargo run -p iris -- --config configs/iris.example.yaml
# kumomta.stub + rspamd.stub default true → no live MTA/scanner needed.
# HTTP API serves on :8080 (per config). OpenAPI at /openapi.json.
```

Expected: migrations apply, the bootstrap owner is seeded (empty DB only), the 13 workers start
(supervised), and the server logs structured startup lines including the bound address.

## 3. Run the frontend

```sh
cd frontend
pnpm install
pnpm gen:api        # regenerate the TS client from the backend OpenAPI document
pnpm dev            # Vite dev server; proxies /api to :8080
```

## 4. End-to-end validation scenarios

Each maps to a spec success criterion / user story. Run via the UI or `curl` against `/api/v1`
(see `contracts/openapi.yaml`).

### SC-001 — Fresh DB → applied config (US1 + US2)
1. `POST /auth/login` with the bootstrap admin → if `mfa_required`, enroll/confirm MFA, then
   `POST /auth/mfa/verify` → receive a session token.
2. Create a listener, a VMTA, a VMTA group, and a routing rule (POST each).
3. `GET /kumo-config/preview` → returns `content`, `checksum`, `init_checksum`, `lint_issues: []`,
   `valid: true`.
4. `POST /kumo-config/apply` → `restarted: true` (listener is an init change) in stub mode;
   response reports checksum + summary; the apply appears in `GET /audit`.

**Pass**: all steps succeed without leaving the API/UI; apply is audited.

### SC-003 — Deterministic policy
- Call `GET /kumo-config/preview` twice with no config change → identical `checksum` and byte-identical
  `content`. Reorder two routing rules with equal priority differently in two runs of the assembler →
  still identical output (stable sort). **Pass**: checksums match.

### SC-004 — RBAC (US1)
- Log in as a `viewer`; attempt `POST /vmtas` → `403` with `error.code = PERMISSION_DENIED`; confirm no
  VMTA was created. **Pass**: denied + no state change.

### SC-005 — Invalid policy never applied + restart detection
- Inject a config that renders invalid Lua (test fixture) → `GET /kumo-config/preview` reports
  `valid: false` with `lint_issues`; `POST /kumo-config/apply` is rejected and nothing is written to the
  stub. Change a non-init entity (e.g. a routing rule) and apply → `restarted: false` (reload). Change a
  listener and apply → `restarted: true`. **Pass**: invalid never applied; reload/restart correct.

### SC-006 — Log ingest → mail record → auto-suppression (US3)
- Push sample KumoMTA log records (incl. a hard bounce) onto `iris.mail.events` (test helper) → they
  appear in `GET /mail-records`; with `auto_suppress_hard_bounces` on, the bounced recipient appears in
  `GET /suppressions`. Re-deliver the same stream entries → no duplicates in `mail-records`.
  **Pass**: ingested, suppressed, no double-count.

### SC-007 — Secret handling
- `POST /monitoring/accounts` then `.../password` → `GET /monitoring/accounts/{id}` never returns the
  password; the DB column holds ciphertext; logs contain no plaintext. Start the backend without
  `IRIS_MONITORING_KEY` and attempt to store a credential → refused with a clear error.
  **Pass**: no secret leakage; fail-closed without a key.

### SC-008 — Stub mode
- The entire flow above runs with `kumomta.stub=true` and `rspamd.stub=true` and no `kumod`/rspamd
  present. **Pass**: full ingest/observe/apply path works.

### SC-009 — Worker supervision
- Trigger an induced panic in a worker (test-only hook) → the process stays up, the worker restarts, and
  an entry appears in `GET /worker-errors`. **Pass**.

## 5. Tests & coverage gate

```sh
cargo test --workspace                 # unit + integration + contract
cargo llvm-cov --workspace --fail-under-lines 80
cd frontend && pnpm test && pnpm e2e   # Vitest + Playwright
```

**Pass**: all green; backend line coverage ≥ 80% (constitution gate).

## 6. Production notes (beyond quickstart)

- Set `kumomta.stub=false`, provide `reload_command`/`reload_url` and `restart_command`/`restart_url`
  (a missing restart hook degrades init changes to reload + a "manual restart required" flag).
- Provide real `IRIS_SESSION_SECRET`, `IRIS_MONITORING_KEY`, ACME binds/dirs, and `prometheus_url`.
- Deployment artifacts live under `deploy/` (Docker images, compose, Debian/RPM systemd package).
