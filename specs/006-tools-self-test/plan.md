# Implementation Plan: Tools → Self Test (System Health Doctor)

**Branch**: `006-tools-self-test` | **Date**: 2026-12-24 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `/specs/006-tools-self-test/spec.md`

## Summary

Add a **Tools** navigation section whose first item, **Self Test**, runs an on-demand, read-only,
whole-system health check derived from the current configuration and renders it on one page. The
check enumerates configured VMTAs, enabled DKIM domains, TLS-configured listeners, and per-domain
egress TLS policies, then verifies the external reality of each: DNS (EHLO A/AAAA, egress-IP PTR +
forward-confirmed reverse DNS, MX), DKIM (`selector._domainkey` TXT published and matching iris's
configured public key), SPF (`v=spf1` presence + multi-record flag), and TLS (chain validity,
expiry with near-expiry warning, hostname match). Each check runs independently with a per-check
timeout, produces pass/warn/fail/unknown + observed value + remediation hint, and rolls up into one
aggregate verdict.

**Technical approach**: a new focused crate `iris-selftest` holds the check *engine* behind two
probe traits (`DnsProbe`, `TlsProbe`) with real implementations (hickory-resolver, tokio-rustls +
webpki-roots) and fake implementations for deterministic unit tests — no network in tests. A thin
`iris-api` handler enumerates the active config via existing repositories, builds the check targets,
invokes the engine concurrently, and returns the report in the standard `{data: …}` envelope behind
a new `tools:read` RBAC permission. The frontend adds a `Tools` NavSidebar section and a
`tools/SelfTest.vue` page that triggers the run and renders the grouped report, generalizing the
existing single-domain `DomainCheck.vue`.

## Technical Context

**Language/Version**: Rust (edition 2021, workspace toolchain) backend; Vue 3 + TypeScript frontend.

**Primary Dependencies**: axum (HTTP), hickory-resolver 0.24 (DNS: A/AAAA/PTR/MX/TXT), tokio-rustls
0.26 + webpki-roots 0.26 + x509 parsing (TLS cert chain/expiry/hostname), tokio (concurrency +
`timeout`). Frontend: existing `services/http` `apiFetch`, Vue Router, NavSidebar. All backend deps
already present in the workspace.

**Storage**: None added. Reads existing config via repositories (`list_vmtas`, `list_listeners`,
`DkimRepo::list`, `TlsRepo::list`); the report is transient (not persisted).

**Testing**: `cargo test` — unit tests for the engine with fake `DnsProbe`/`TlsProbe` (deterministic,
no network); contract test for the endpoint shape + RBAC; frontend component test of the page render
states. Target ≥80% line coverage on the new crate (constitution III).

**Target Platform**: Linux server (backend) + browser SPA (frontend).

**Project Type**: Web application (Rust workspace backend + Vue SPA frontend).

**Performance Goals**: A representative config (a few dozen targets) completes within ~30s (SC-005)
via concurrent checks; each external lookup bounded by a per-check timeout (~5s default) so the run
never hangs (FR-014).

**Constraints**: Strictly read-only (FR-015); per-check isolation — one dead target never aborts the
report (FR-013); server-side RBAC gate (FR-002); no secret material (DKIM private keys, cert keys)
in responses (constitution VIII — only public keys / cert metadata are reported).

**Scale/Scope**: One new crate (`iris-selftest`), one new API endpoint, one new permission, one new
frontend page + nav section. Tens to low-hundreds of check targets per run.

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

- **I. Functional Parity First**: New capability (the original had no system self-test); no existing
  behavior removed. The single-domain Domain Readiness check is preserved unchanged and generalized
  alongside, not replaced. PASS.
- **II. Rust Safety & Idioms**: No `unsafe`. Typed report enums (`CheckStatus`, `CheckCategory`),
  `Result`/typed errors, immutable report values. Probe traits keep I/O at the boundary. PASS.
- **III. Test-First**: Engine designed around injectable `DnsProbe`/`TlsProbe` so checks are unit
  tested deterministically before the real implementations; contract test for endpoint+RBAC;
  frontend render test. ≥80% coverage on the new crate. PASS (enforced in tasks: tests precede impl).
- **IV. Clean REST API**: One new REST route returning the `{data: …}` envelope, RBAC-gated,
  input-validated (no untrusted input beyond the auth context — targets come from stored config).
  PASS.
- **V. Deterministic Policy Generation**: Not applicable — this feature renders no kumod policy; it
  only reads config and queries the outside world. N/A.
- **VI. Small, Focused Modules**: The check engine is a new small crate split into `dns`, `tls`,
  `dkim`, `report`, `engine` modules; the API handler stays thin (enumerate → call → serialize).
  PASS.
- **VII. Observability & Auditability**: Read-only diagnostic — no audit-logged mutation. The run
  result carries a timestamp and per-check observed values for diagnosis (FR-016). A single
  info-level audit/event entry MAY record that a self test was run (no state change). PASS.
- **VIII. Security by Default**: RBAC `tools:read` enforced server-side. Responses expose only
  public DNS facts, configured public keys, and certificate metadata — never private keys or key
  file contents. TLS validation uses the system/webpki trust roots. PASS.

No violations → Complexity Tracking left empty.

## Project Structure

### Documentation (this feature)

```text
specs/006-tools-self-test/
├── plan.md              # This file
├── research.md          # Phase 0 output
├── data-model.md        # Phase 1 output
├── quickstart.md        # Phase 1 output
├── contracts/           # Phase 1 output (openapi fragment)
└── tasks.md             # Phase 2 output (/speckit-tasks)
```

### Source Code (repository root)

```text
crates/
├── iris-selftest/                 # NEW focused crate: the check engine
│   ├── Cargo.toml
│   ├── src/
│   │   ├── lib.rs                 # run(targets, opts) -> SelfTestReport; re-exports
│   │   ├── report.rs              # CheckStatus, CheckCategory, CheckResult, SelfTestReport, verdict rollup
│   │   ├── target.rs              # CheckTarget inputs (Vmta/Dkim/Spf/Tls) — plain data from config
│   │   ├── probe.rs               # DnsProbe + TlsProbe traits + probe result types
│   │   ├── dns.rs                 # A/AAAA, PTR + FCrDNS, MX, TXT(SPF), TXT(DKIM) check logic (pure over DnsProbe)
│   │   ├── tls.rs                 # chain/expiry/hostname check logic (pure over TlsProbe)
│   │   ├── dkim.rs                # DKIM TXT parse + configured-public-key match
│   │   ├── engine.rs              # concurrent orchestration + per-check timeout
│   │   └── live.rs                # real DnsProbe (hickory) + TlsProbe (tokio-rustls/webpki)
│   └── tests/
│       ├── dns_checks.rs          # fake DnsProbe → deterministic DNS/DKIM/SPF cases
│       ├── tls_checks.rs          # fake TlsProbe → chain/expiry/hostname cases
│       └── engine.rs              # isolation + timeout + rollup
└── iris-api/
    └── src/
        ├── handlers/
        │   └── self_test.rs       # NEW thin handler: enumerate config → build targets → run engine → {data}
        └── lib.rs                 # register GET/POST /tools/self-test
    crates/iris-core/src/permission.rs   # add Permission::ToolsRead ("tools:read") + role grants

frontend/
└── src/
    ├── pages/tools/
    │   └── SelfTest.vue           # NEW page: run + grouped report + aggregate + timestamp
    ├── router/index.ts            # add /tools/self-test route
    └── components/NavSidebar.vue  # add "Tools" section with "Self Test" item (permission tools:read)
```

**Structure Decision**: Web-application layout (existing). The diagnostic logic goes in a new
focused crate `iris-selftest` (constitution VI) with trait-boundary I/O so it is unit-testable
without network (constitution III); `iris-api` gains a thin handler + one route + one permission;
the frontend gains one page, one route, and one nav section. This maximizes reuse of the existing
hickory DNS logic (`handlers/domain_check.rs`) and the `apiFetch`/NavSidebar/PageHeader frontend
patterns.

## Complexity Tracking

> No constitution violations — section intentionally empty.
