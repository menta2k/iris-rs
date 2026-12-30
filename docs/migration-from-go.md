# Migration: Go `iris` → Rust `iris-rs`

A practical runbook for cutting a live KumoMTA control plane over from the
original Go [`iris`](https://github.com/menta2k/iris) to `iris-rs`, with no loss
of operator configuration and minimal mail-flow disruption.

> `iris-rs` targets **exact functional parity** with Go `iris`
> (see [`specs/001-kumomta-control-plane/parity-audit.md`](../specs/001-kumomta-control-plane/parity-audit.md)).
> The control plane configures KumoMTA and ingests its logs; it is **not** the MTA.
> KumoMTA itself keeps running throughout — this migration swaps the control
> plane in front of it, not the mail server.

---

## 1. What actually migrates (and what does not)

`iris-rs` ships its **own** database schema
([`crates/iris-db/migrations/0001_core.sql` … `0009_injection.sql`](../crates/iris-db/migrations/))
and rebuilds all *observability* data (mail records, bounces, feedback, DMARC)
from KumoMTA's **live Redis log stream** — not from the old database. So the
migration splits cleanly into three buckets:

| Bucket | Examples | Strategy |
|--------|----------|----------|
| **Operator configuration** (migrate) | users, roles, MFA enrollments, listeners, VMTAs, VMTA groups, routing rules, warmup schedules, blueprints, automation rules, DKIM domains, TLS policies, bounce rules, feedback loops, inbound routes, monitoring accounts, injection credentials, global settings, subject classifications, event processors, retention policies, ACME account/certs | **Export → transform → import** (§4) |
| **Encrypted secrets** (re-encrypt) | mailbox passwords, injection passwords, session secret, DKIM private keys | **Decrypt with old key → re-encrypt with new key** (§5) |
| **Observability time-series** (rebuild, do *not* migrate) | mail_records, bounces, feedback_reports, dmarc_reports, rspamd results, worker errors | **Rebuilt from the live Redis stream** once `iris-rs` is consuming; optionally backfill history (§6) |

**Why not lift-and-shift the old DB?** The two schemas differ (table names,
column types, the `{data,meta}`-shaped API, TimescaleDB hypertable definitions,
and the AES-GCM-at-rest encryption). A dump/restore would not satisfy
`iris-rs`'s migrations or its secret-encryption invariant. Export the *logical*
configuration instead.

---

## 2. Architectural deltas to brief the team on

These change operator/integration habits even at full parity:

- **API shape.** Go `iris` exposed a Kratos gRPC-gateway API; `iris-rs` exposes a
  clean HTTP/JSON REST API under `/api/v1` with a `{ "data": …, "meta"?: … }`
  envelope. Any external scripts calling the old gateway must be repointed.
  The one deliberately wire-compatible surface is **injection on `/api/inject`**
  (since v0.16.0). Set `IRIS_INJECTION_HTTP_ADDR=:8025` to keep the port too; without
  it, the path is on the admin port. `/api/v1/inject` has another format. See
  [Mail over HTTP](greenarrow-injection.md).
- **Frontend.** The UI is rebuilt in Vue 3 + TypeScript. Bookmarks/deep links change.
- **Policy generation.** `iris-rs` compiles a typed config snapshot into a
  **lint-gated, deterministic** KumoMTA Lua policy with dual checksums
  (full vs. init-block) driving reload-vs-restart. See
  [`docs/kumomta-config.md`](./kumomta-config.md). The *generated* `policy.lua`
  may differ textually from the Go output while producing equivalent behaviour —
  diff **behaviour**, not bytes.
- **Secrets.** Encrypted at rest with AES-GCM under `IRIS_SECRET_KEY` (hex 32-byte
  key). Values are never serialized back out. A **new key** means all stored
  secrets must be re-encrypted (§5).
- **Stub mode.** `iris-rs` boots and serves with no live kumod/rspamd/CA/IMAP
  (`kumomta.stub: true`, `rspamd.stub: true`), which makes the parallel-run and
  dress-rehearsal phases safe. See [`docs/configuration.md`](./configuration.md).

---

## 3. Pre-migration checklist

- [ ] Freeze config changes in Go `iris` for the cutover window (or accept that
      late edits must be re-applied by hand).
- [ ] Record the **old** `iris` secret/encryption key — required to decrypt
      stored secrets for re-encryption (§5). Treat it as a secret; never commit it.
- [ ] Provision the `iris-rs` dependencies: PostgreSQL **with TimescaleDB**, and
      Redis (the same Redis KumoMTA logs into, or one that mirrors it).
- [ ] Generate a fresh 32-byte AES key: `openssl rand -hex 32` → `IRIS_SECRET_KEY`.
- [ ] Generate a session secret (≥ 32 bytes) → `IRIS_SESSION_SECRET`.
- [ ] Inventory external callers of the old gRPC-gateway API and the injection API.
- [ ] Capture a parity baseline: current listeners, VMTAs, routing, DKIM selectors,
      suppressions count, injection credentials, monitoring accounts.
- [ ] Back up the Go `iris` database (safety net for rollback).

---

## 4. Configuration export → import

Because the schemas differ, migrate the *logical* configuration via the APIs,
not via SQL. Two supported approaches:

### 4a. API-to-API transfer (recommended)

Write a one-shot script that reads each resource from the **old** gateway and
`POST`s it to the **new** REST API. The resource set and payload shapes are the
REST contract in [`specs/001-kumomta-control-plane/contracts/openapi.yaml`](../specs/001-kumomta-control-plane/contracts/openapi.yaml);
the end-to-end journeys in [`crates/iris-api/tests/e2e.rs`](../crates/iris-api/tests/e2e.rs)
show the exact request bodies for every create. Order matters — honour
dependencies:

1. **Users & roles** first (so `created_by`/ownership resolve). Bootstrap the
   first owner from env on the empty DB (`IRIS_BOOTSTRAP_ADMIN_EMAIL` /
   `IRIS_BOOTSTRAP_ADMIN_PASSWORD`), then create the rest via `POST /users`.
   MFA secrets cannot be exported from the old system in plaintext — operators
   **re-enroll TOTP** after cutover (`POST /auth/mfa/enroll`).
2. **Outbound**: VMTAs → VMTA groups (reference VMTA ids) → listeners → routing
   rules → blueprints (`/blueprints/seed`) → automation rules.
   Warm-up schedules have another form here: create them anew with a plan of daily numbers
   for addresses that are still being warmed up.
3. **Deliverability**: DKIM domains (see §5 for the private-key decision),
   TLS policies, bounce rules, feedback loops, suppressions.
4. **Inbound**: inbound routes.
5. **Monitoring**: accounts (with mailbox passwords, §5) → probes.
6. **Operations**: global settings (`PUT /global-settings`), subject
   classifications, event processors, retention policies, system-monitor
   settings, ACME account + certificates (or let `iris-rs` re-issue, §7).
7. **Injection**: injection credentials (with passwords, §5).

Validate each step by `GET`-ing the resource back and diffing against the source.

### 4b. SQL export → transform → REST import

If the old gateway is already down, `pg_dump` the old config tables, transform
rows to the REST payloads offline, then run the §4a importer. Same ordering.

> **Do not** restore an old dump directly into the `iris-rs` database. Let
> `migrate_on_start: true` build the schema, then import logically.

---

## 5. Secret re-encryption

Secrets in `iris-rs` are AES-GCM-encrypted under `IRIS_SECRET_KEY` and are never
returned by any endpoint. You therefore cannot read them out of the old system
through its API either (same invariant). Re-encryption path:

1. **Decrypt** each secret from the old store using the **old** key, offline
   (mailbox passwords, injection passwords, DKIM private keys).
2. **Import the plaintext through the new API**, which re-encrypts under the new
   key: `POST /monitoring/accounts` (field `password`),
   `POST /injection-credentials` (field `password`),
   `PUT …/password` for rotations.
3. **DKIM private keys**: the cleanest path is to **re-generate** keys in
   `iris-rs` (`POST /dkim-domains`, which generates server-side) and publish the
   new public selectors in DNS. Only port the *existing* private key if you must
   avoid a DNS change and have an import path for it — generation is the
   parity-safe default.
4. The **session secret** (`IRIS_SESSION_SECRET`) is newly generated; all users
   simply log in again. No migration needed.

Never log, echo, or commit any decrypted value. Do the decrypt/re-encrypt on a
trusted host and discard the plaintext immediately after import.

---

## 6. Observability data (rebuild, optional backfill)

Mail/bounce/feedback/DMARC data is produced by the workers consuming KumoMTA's
Redis streams. Once `iris-rs` is pointed at that Redis and its `log-stream`,
`dsn`, `dmarc`, and `rspamd-ingest` workers are running, **new** events populate
the TimescaleDB hypertables automatically — no migration step.

- **History**: if you need the old mail history visible in `iris-rs`, that is a
  separate, optional backfill (transform old rows into the new hypertable shape).
  Most deployments accept a clean cutover and keep the old DB read-only for
  historical lookups during a grace period.
- **Suppressions** are the exception: they are *operational*, not just
  historical. Migrate them as configuration (§4, step 3) so sending behaviour is
  preserved from minute one.

---

## 7. KumoMTA policy cutover

1. With config imported, call `GET /kumo-config/preview` and confirm
   `valid: true` with no lint issues.
2. **Diff behaviour** against the policy Go `iris` currently has deployed
   (listeners, egress identities, routing, DKIM, TLS policy, suppressions).
   Expect textual differences; confirm equivalence of effect.
3. Point `iris-rs` at the real kumod (`kumomta.stub: false`, set
   `kumomta.config_path` and the restart hook) only when ready to take over
   policy writes. Until then run with `stub: true` so the two control planes do
   not both write kumod.
4. Apply: `POST /kumo-config/apply`. The first apply (new init block) performs a
   **restart**; subsequent non-init changes **reload**. See
   [`docs/kumomta-config.md`](./kumomta-config.md).

**Single-writer rule:** never let Go `iris` and `iris-rs` both write/reload the
same kumod. Decommission the old writer the moment `iris-rs` takes over policy.

---

## 8. Cutover sequence (recommended)

```
Phase 0  Dress rehearsal  iris-rs in stub mode on a copy of prod config;
                          run §4 importer + scripts/smoke-test.sh; fix gaps.
Phase 1  Parallel deploy  iris-rs live, kumomta.stub=true (reads Redis logs,
                          serves UI/API) — Go iris still owns policy writes.
Phase 2  Validate         parity-audit walk-through + smoke test green against
                          the real data; operators re-enroll MFA.
Phase 3  Flip writer      stop Go iris policy writes; set iris-rs
                          kumomta.stub=false; POST /kumo-config/apply.
Phase 4  Repoint clients  external API callers → /api/v1; injectors keep
                          /api/inject; send one test mail.
Phase 5  Decommission     retire Go iris; keep old DB read-only for the grace
                          period; rotate the old secret key out of use.
```

Phases 0–2 are non-destructive and reversible; the point of no easy return is
Phase 3 (the policy-writer flip).

---

## 9. Validation

- **Smoke test**: `BASE=… ADMIN_EMAIL=… ADMIN_PASSWORD=… ./scripts/smoke-test.sh`
  exercises auth, outbound+apply, deliverability, inbound, monitoring,
  operations, and injection against the running instance.
- **E2E journeys**: `cargo test -p iris-api --test e2e` runs the multi-story
  flows (needs Postgres).
- **Parity walk-through**: tick every row of
  [`parity-audit.md`](../specs/001-kumomta-control-plane/parity-audit.md) against
  the live instance.
- **Spot-check**: suppressions count matches the baseline; a test injection is
  accepted; a probe reports placement; the dashboard summary is populated.

---

## 10. Rollback

- **Before Phase 3**: stop `iris-rs`; Go `iris` is still the policy writer and
  untouched — nothing to undo beyond discarding the `iris-rs` database.
- **After Phase 3**: re-enable Go `iris` policy writes (its config was frozen and
  backed up in §3), set `iris-rs` back to `kumomta.stub=true` or stop it, and let
  Go `iris` reload kumod. Because KumoMTA itself never stopped, mail flow is
  unaffected by the control-plane rollback.
- Keep the old secret key and DB backup until the grace period ends.

---

## 11. Risks & mitigations

| Risk | Mitigation |
|------|------------|
| Two control planes write kumod at once | Single-writer rule (§7); keep `iris-rs` in stub until Phase 3 |
| Secret key mishandling during re-encryption | Offline on a trusted host; discard plaintext; never log/commit (§5) |
| External callers break on API change | Inventory in §3; repoint in Phase 4; `/api/inject` stays wire-compatible |
| MFA cannot be ported | Operators re-enroll TOTP post-cutover (§4) |
| DKIM DNS churn from key regen | Prefer regen + DNS update, or port keys if DNS must stay fixed (§5) |
| Generated policy differs textually | Diff behaviour not bytes; preview + lint gate before apply (§7) |
| Lost mail history | Keep old DB read-only; optional backfill (§6) |

---

## Appendix: config & env mapping

`iris-rs` is configured by `configs/iris.example.yaml` plus `IRIS_*` env
overrides (see [`docs/configuration.md`](./configuration.md)). The migration-
relevant keys:

| Setting | Key / env | Note |
|---------|-----------|------|
| Database DSN | `data.database.dsn` / `IRIS_DATABASE_DSN` | PostgreSQL + TimescaleDB |
| Run migrations on boot | `data.database.migrate_on_start` | `true` builds the fresh schema |
| Redis | `data.redis.addr` / `IRIS_REDIS_ADDR` | the KumoMTA log stream source |
| Session secret | `auth.session_token_secret` / `IRIS_SESSION_SECRET` | ≥ 32 bytes; newly generated |
| Secret key (AES) | `auth.secret_key` / `IRIS_SECRET_KEY` | hex 32-byte; the new encryption key |
| First-owner bootstrap | `IRIS_BOOTSTRAP_ADMIN_EMAIL` / `IRIS_BOOTSTRAP_ADMIN_PASSWORD` | seeds an empty DB only |
| KumoMTA stub | `kumomta.stub` | `true` during parallel run; `false` to own policy writes |
| kumod policy path / restart hook | `kumomta.config_path`, `kumomta.restart_command`/`restart_url` | set before Phase 3 |
| rspamd stub | `rspamd.stub` | `true` until a live scanner is wired |
