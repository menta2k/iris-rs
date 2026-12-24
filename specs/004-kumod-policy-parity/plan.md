# Implementation Plan: kumod Policy Parity & Mass-Mailing Throughput

**Branch**: `004-kumod-policy-parity` | **Date**: 2026-12-23 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `/specs/004-kumod-policy-parity/spec.md`

## Summary

Close the valuable gaps between the iris-rs generated kumod policy and the mature Go iris policy,
prioritized for mass mailing. Five increments, each rendering into the generated Lua policy **only when
configured** so the default render stays byte-identical: (US1) VERP envelope rewrite + bounce-domain
acceptance that closes the async-bounce → auto-suppress loop; (US2) cluster-wide egress throttles, stable
per-message egress-source pinning, traffic shaping/IP warmup, and connection limits/timeouts; (US3) a
low-overhead log transport that writes mail-event records straight to the shared Redis stream the
`log-stream` worker already drains, removing the per-record HTTP POST; (US4) real inbound maildir/webhook
delivery wired through `get_queue_config`; (US5) rspamd scan enrichment (spam headers + result-stream
rows + fail-open). All policy additions flow through the existing deterministic, lint-gated template
pipeline (`iris-policy`), config through `iris-config`, secrets through `iris-secrets` (encrypted at rest),
and are validated by the existing live `tests/e2e-mail` and `tests/e2e-cluster` harnesses.

## Technical Context

**Language/Version**: Rust (workspace edition per `rust-toolchain.toml`), async/tokio + axum; Vue 3 + TS
frontend (unchanged by this feature except optional config surfaces).

**Primary Dependencies**: minijinja (policy template render, `iris-policy`), serde, `redis` crate (streams
+ throttles, `iris-redis`), `hmac`/`sha2` (VERP authenticator; already in the dependency graph via
`iris-secrets`), reqwest (existing), KumoMTA `kumo.*` Lua API (target of generated policy).

**Storage**: PostgreSQL/TimescaleDB (config, suppressions, mail records); Redis/Valkey (streams incl.
`iris.mail.events`, suppression cache, cluster-wide throttles). Secrets AES-GCM encrypted at rest in PG,
materialized to local `0600` files per node by `iris-secrets`.

**Testing**: `cargo test` (unit + integration per crate), golden/determinism/lint tests in
`crates/iris-policy/tests/`, live harnesses `tests/e2e-mail/run.sh` and `tests/e2e-cluster/*.sh` against
real kumod + Valkey.

**Target Platform**: Linux server (single-node default; multi-node cluster optional).

**Project Type**: Workspace of focused crates + `bin/iris` control plane; generates config for an external
mail engine (KumoMTA / kumod).

**Performance Goals**: Mass-mailing throughput — cluster-wide limits hold aggregate send at the configured
cap regardless of node count; per-message log delivery drops one network round-trip vs HTTP POST; policy
render stays O(config size) and deterministic.

**Constraints**: Default (unconfigured) rendered policy MUST stay byte-identical (golden tests);
generated policy MUST pass the lint gate for every config; secrets never logged/returned/serialized in
plaintext or placed in the cluster-published config snapshot; single-node behavior unchanged.

**Scale/Scope**: Five user stories; touches `iris-policy` (template + render context), `iris-config`
(new config structs), `iris-core` (snapshot + deliverability/VERP + validation), `iris-secrets` (VERP +
webhook secrets), `iris-workers` (bounce correlation already partly present via `dsn.rs`; log transport),
`iris-redis` (throttles config), `bin/iris` (wiring), and the e2e harnesses. No change to KumoMTA itself.

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

- **I. Functional Parity First** — PASS. Each story restores a behavior present in the Go iris policy
  (VERP/bounce, maildir/webhook, rspamd enrichment, throttles/shaping, redis-direct logging). The one
  intentional divergence (DKIM keys NOT inlined) is recorded in the spec with justification and the
  maintainer's sign-off, and preserves the capability (keys still reach every node) by a more secure
  means — parity of behavior, not of implementation.
- **II. Rust Safety & Idioms** — PASS. New logic (VERP encode/verify, bounce classification, source-pin
  hash, config validation) lives in typed Rust with `Result`/typed errors; no `unsafe`. Config structs are
  immutable value types; illegal states (e.g. a webhook route with no endpoint) are constructor-validated.
- **III. Test-First** — PASS (planned). TDD per Principle III: render/golden tests and unit tests written
  red first (e.g. VERP round-trip encode↔verify, source-pin stability, template renders-only-when-config),
  then implementation, then e2e. Target ≥80% on new non-live code; live-only paths covered by e2e harness.
- **IV. Clean REST API Boundary** — PASS. Any new config surfaces are REST/JSON on the existing axum API
  with server-side RBAC (FR-052); no byte-compatibility constraint.
- **V. Robust, Deterministic Policy Generation** — PASS (central to this feature). All additions go through
  the `iris-policy` minijinja template + lint gate; each gated so unconfigured → no output (FR-050/051);
  golden + determinism tests guard byte-identical default (SC-010). No fragile string concatenation.
- **VI. Small, Focused Modules** — PASS. New code is split by concern into existing small crates
  (`iris-core::deliverability` for VERP, `iris-config` for new structs, `iris-secrets` for secrets,
  `iris-redis` for throttles) rather than one large module; files kept ≤ ~400 lines.
- **VII. Observability & Auditability** — PASS. Scan results and bounce events are recorded to existing
  streams/records; config changes are audited by the existing mechanism; render stays deterministic and
  previewable.
- **VIII. Security by Default** — PASS. No secret is ever logged/returned/serialized in plaintext or
  placed in the published snapshot (FR-008/032, SC-011): the VERP key is an operator-set env var the
  control plane never holds (FR-008 revised), and per-route webhook signing secrets are AES-GCM
  encrypted at rest and materialized per node to kumod's env. VERP authenticator prevents forged-bounce
  suppression (FR-002, SC-002); all new boundary input validated
  (FR-053); RBAC server-side (FR-052); DKIM keys stay encrypted + locally materialized (FR-054).

**Result**: PASS — no violations; Complexity Tracking not required.

## Project Structure

### Documentation (this feature)

```text
specs/004-kumod-policy-parity/
├── plan.md              # This file
├── research.md          # Phase 0 output
├── data-model.md        # Phase 1 output
├── quickstart.md        # Phase 1 output
├── contracts/           # Phase 1 output (config schema + REST deltas)
├── checklists/
│   └── requirements.md  # Spec quality checklist (from /speckit-specify)
└── tasks.md             # Phase 2 output (/speckit-tasks)
```

### Source Code (repository root)

```text
crates/
├── iris-core/
│   └── src/
│       ├── deliverability.rs   # US1: VERP encode/verify (extend existing decode_verp), bounce correlation helpers
│       ├── snapshot.rs         # US1-5: new ResolvedGlobalSettings fields (bounce domains, throttles, shaping, log transport, scan)
│       └── model.rs            # US1/US4: bounce-domain map, inbound-route delivery action, egress limits value types
├── iris-config/
│   └── src/
│       ├── global.rs           # US1-5: config structs (verp, bounce_domains, egress_limits, shaping, log_transport, scan)
│       └── ...                 # route delivery action (maildir/webhook) on existing inbound-route config
├── iris-secrets/
│   └── src/                    # US4: webhook signing secret (encrypted at rest, write_env_file materialize). VERP key = operator env, not here
├── iris-policy/
│   └── src/
│       ├── templates/policy.lua.jinja  # US1-5: gated blocks (VERP rewrite, bounce listener, get_queue_config maildir/webhook,
│       │                               #        throttles, egress pin, shaping, scan enrichment); redis-direct log hook (US3)
│       ├── render.rs / apply.rs        # inject new render context (builders mirror with_suppression_redis precedent)
│       └── lint.rs                     # ensure new blocks pass existing lint gate
├── iris-redis/
│   └── src/                    # US2: cluster-wide throttle config helper; US3: XADD target already present (streams.rs)
├── iris-workers/
│   └── src/
│       ├── dsn.rs              # US1: align bounce ingest/correlation with new VERP format; feed suppression
│       ├── log_stream.rs       # US3: consumer unchanged (same stream/record); verify parity
│       └── rspamd.rs           # US5: result-stream row shape (consumer already exists)
├── iris-rspamd/
│   └── src/                    # US5: probe headers (From/Rcpt/Deliver-To), verdict→header mapping
└── bin/iris/
    └── src/main.rs             # wire new config → PolicyService builders + secret seeds (mirror existing with_* wiring)

tests/
├── e2e-mail/run.sh             # US1/US4/US5: VERP bounce round-trip, maildir file, webhook POST+signature, scan headers
└── e2e-cluster/*.sh            # US2/US3: cluster-wide throttle shared cap, egress pin across retries, redis-direct log parity
```

**Structure Decision**: Reuse the existing focused-crate workspace (Principle VI). No new crate is needed;
each story extends the crate that already owns its concern. The generated-policy changes are concentrated
in the single `policy.lua.jinja` template plus its render-context plumbing, exactly as the just-shipped
suppression gate was done (the `with_suppression_redis` builder is the precedent to mirror).

## Complexity Tracking

> No constitution violations — section intentionally empty.
