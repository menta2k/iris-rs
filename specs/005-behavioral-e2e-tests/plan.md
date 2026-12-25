# Implementation Plan: Behavioral e2e & Integration Tests (KumoMTA honors generated config)

**Branch**: `005-behavioral-e2e-tests` | **Date**: 2026-12-23 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `specs/005-behavioral-e2e-tests/spec.md`

## Summary

Add a behavioral verification suite that proves a live KumoMTA, loaded with an iris-generated
policy, actually *behaves* as configured — not merely that iris renders correct policy text. The
suite runs in two passes (standalone, then cluster) and is driven through a **typed environment-provider
abstraction** so the identical scenarios run against the existing local container stacks today and
against operator-provided KVMs/hosts over SSH later, with **per-scenario capability-gated skips**.

Technical approach: introduce a Rust harness crate (`tests/e2e-behavior/`) that owns the provider
trait, a dynamic/taggable scenario registry (via `libtest-mimic`), capability gating, observation
helpers (DKIM verification, metrics parsing, side-effect reads), and failure-on-diagnostic capture.
It **reuses the existing harness assets** rather than reimplementing them: the standalone
`tests/e2e-mail/` compose stack + helper services (controllable SMTP sink with `/behavior` failure
injection, injector, rspamd, seed, log bridge) and the `tests/e2e-cluster/` 3-node compose stack.
The proven bash scenarios (`m1`–`m8`, `v1`–`v8`) serve as the behavioral oracle; each is expressed
as a provider-driven Rust scenario, and gap behaviors the current scripts don't assert are added
(loaded-policy checksum integrity, DKIM signature verification, EHLO/SOCKS-proxy on the wire,
cluster aggregate throttle, stable source pinning).

## Technical Context

**Language/Version**: Rust (stable, pinned by `rust-toolchain.toml`), workspace edition 2021.

**Primary Dependencies** (harness crate, dev/test only — no change to product crates):
- `libtest-mimic` — custom test harness giving a dynamic scenario list with per-scenario names,
  tag filtering, and first-class *skipped(reason)* results (the capability-gating mechanism).
- `tokio` + `reqwest` — drive the iris REST API, the sink control endpoints, webhook captures, and
  kumod `/metrics`.
- `mail-auth` (or equivalent pure-Rust DKIM verifier) — verify DKIM signatures on delivered mail.
- `serde`/`serde_json`, `anyhow`/`thiserror` (typed harness errors).
- Observation backends obtained *through the provider*: Valkey reads, Postgres reads, log reads,
  file reads. Default (compose) provider implements these by shelling to `docker exec`/`docker logs`
  and the helper services; SSH provider implements them over an SSH channel.
- `openssh` (or `std::process` + system `ssh`) for the SSH provider.
- Reuses `crates/iris-testkit` helpers where applicable.

**Storage**: The suite does not own storage; it *configures* via the iris REST API and *observes*
Postgres/TimescaleDB rows and Valkey keys read-only through the provider.

**Testing**: `cargo test` for the harness library's own unit tests (provider selection, capability
matching, scenario registry, metrics/DKIM/observation helpers, diagnostic bundling). The behavioral
scenarios themselves are the Contract/E2E layer, run via the `libtest-mimic` harness binary and
selected by tag (`standalone`/`cluster`, `live`/`ci-safe`) and provider (env-selected).

**Target Platform**: Linux. Environments: (a) local Docker Compose (default provider), (b) operator
KVMs/bare hosts over SSH (second provider).

**Project Type**: Verification/test harness (new workspace crate) for a web-service + HA cluster.

**Performance Goals**: Functional behavior only (no load/perf benchmarking). A full standalone pass
completes within a documented bounded budget (target ≤ ~15 min on the default provider); each
scenario is individually time-boxed with explicit observation windows.

**Constraints**:
- MUST NOT change iris's default rendered policy or add always-on runtime features (FR-032).
- Secrets (DKIM keys, VERP HMAC, webhook signing) MUST NOT appear in plaintext in the policy or the
  cluster snapshot; the harness uses only test keys and never logs real secret material.
- Timing-sensitive assertions use explicit observation windows/tolerances for determinism.
- Scenarios are infrastructure-agnostic: all infra ops come from the provider; no `docker` assumed
  in scenario code.

**Scale/Scope**: ~12 standalone behavioral scenarios (US1–US4), ~5 cluster scenarios (US6–US8),
plus the provider-portability contract (US5). Two provider implementations.

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

- **I. Functional Parity First** — PASS. This feature adds no product behavior; it *verifies* the
  parity behaviors already shipped in specs 001–004 at runtime. Where a scenario and a spec
  disagree, the spec wins and the mismatch is a defect this suite surfaces.
- **II. Rust Safety & Idioms** — PASS. Harness is idiomatic Rust, no `unsafe`, typed errors, typed
  provider boundary. Immutable scenario/provider descriptors.
- **III. Test-First (NON-NEGOTIABLE)** — PASS with note. The harness *library* code (provider,
  registry, capability gating, observation/DKIM/metrics helpers, diagnostics) is built TDD with unit
  tests and holds ≥80% line coverage; the behavioral scenarios are themselves the Contract/E2E
  layer this principle calls for. Scenarios that need live infra are tagged and may be `#[ignore]`-
  equivalent (skipped) in environments that cannot satisfy them — they do not reduce coverage of the
  harness library.
- **IV. Clean REST API Boundary** — PASS (consumer). The suite drives only the documented REST API;
  it adds no routes. It may surface API contract drift as a defect.
- **V. Robust, Deterministic Policy Generation** — PASS / reinforces. Adds a scenario asserting the
  loaded policy matches iris's preview checksum (Principle V made observable at runtime). Adds no
  nondeterminism to generation and does not alter default output.
- **VI. Small, Focused Modules** — PASS. Provider trait + one module per concern (providers/compose,
  providers/ssh, capability, registry, observe, mail-auth, diag). Files ≤ ~400 lines.
- **VII. Observability & Auditability** — PASS / reinforces. On failure the suite captures a
  diagnostic bundle (loaded policy, kumod logs, relevant metrics) per scenario.
- **VIII. Security by Default** — PASS. Test-only secrets; asserts secrets never leak to policy or
  snapshot; never prints real secret values.

No violations. Complexity Tracking not required (additions below are standard, not deviations).

## Project Structure

### Documentation (this feature)

```text
specs/005-behavioral-e2e-tests/
├── plan.md              # This file
├── research.md          # Phase 0 — decisions (harness lang, test runner, DKIM verify, provider, reuse)
├── data-model.md        # Phase 1 — Scenario, Provider, Capability, Observation, FailureInjection, DiagnosticBundle
├── quickstart.md        # Phase 1 — how to run the suite against compose and against KVMs
├── contracts/
│   ├── provider-contract.md    # The EnvironmentProvider interface contract (the key "interface")
│   └── scenario-catalog.md      # The enumerated scenarios with tags + required capabilities
└── tasks.md             # Phase 2 — created by /speckit-tasks
```

### Source Code (repository root)

```text
tests/e2e-behavior/                 # NEW — the provider-driven behavioral harness (workspace member)
├── Cargo.toml                      # dev harness crate; libtest-mimic, reqwest, tokio, mail-auth, ...
├── src/
│   ├── lib.rs                      # harness entry: registry build, tag/provider selection
│   ├── provider/
│   │   ├── mod.rs                  # EnvironmentProvider trait + Capability enum + Endpoints/Handle types
│   │   ├── compose.rs              # ComposeProvider — wraps tests/e2e-mail + tests/e2e-cluster stacks
│   │   └── ssh.rs                  # SshProvider — same ops over SSH to KVMs/hosts
│   ├── registry.rs                 # Scenario descriptor + tags + required capabilities + skip logic
│   ├── observe.rs                  # side-effect reads: metrics parse, logs, maildir, webhook, valkey, pg
│   ├── dkim.rs                     # DKIM signature verification helper (mail-auth)
│   ├── inject.rs                   # message injection + wire/EHLO/proxy observation helpers
│   └── diag.rs                     # DiagnosticBundle capture on failure (policy + logs + metrics)
└── tests/
    ├── standalone.rs               # harness=false bin: US1–US4 scenarios (tag: standalone)
    └── cluster.rs                  # harness=false bin: US6–US8 scenarios (tag: cluster)

tests/e2e-mail/                     # REUSED (not rewritten): compose.mail.yml, sink, inject, rspamd,
                                    #   seed, logbridge; bash m1–m8 remain as the behavioral oracle
tests/e2e-cluster/                  # REUSED: docker-compose.cluster.yml + v1–v8; v1_dbnode_loss.rs
                                    #   drops into this harness (fulfils its T049 "runner crate" note)

crates/iris-testkit/                # REUSED where helpful (shared fixtures/helpers)
```

**Structure Decision**: A single new dev/test workspace crate `tests/e2e-behavior/` houses the
typed provider abstraction and the scenario registry; it drives the **existing** `tests/e2e-mail`
and `tests/e2e-cluster` compose stacks and helper services through the provider, and (per the
scaffold note in `tests/e2e-cluster/tests/v1_dbnode_loss.rs`) becomes the home the already-written
cluster scenarios drop into. Product crates (`crates/*`, `bin/iris`) are **unchanged** — this is
additive test infrastructure only. The crate is a workspace member so `cargo test -p e2e-behavior`
builds it, but its live scenarios are gated behind env/tags so a plain `cargo test` does not require
Docker or KVMs.

## Complexity Tracking

No constitution violations to justify. Additions (a new dev crate; dev-deps `libtest-mimic`,
`mail-auth`, an SSH client) are standard test tooling and introduce no deviation from the principles.
