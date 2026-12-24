# Quickstart & Validation: Tools → Self Test

Runnable checks that prove the feature works end-to-end. See [spec.md](./spec.md) for requirements,
[data-model.md](./data-model.md) for the report shape, and [contracts/](./contracts/self-test-api.yaml)
for the API.

## Prerequisites

- Workspace builds: `cargo build` (adds the new `iris-selftest` crate).
- A running iris API with some configuration seeded: at least one VMTA (EHLO + egress IP), one
  enabled DKIM domain, and one TLS-configured listener or `require` TLS policy.
- A user session with the `tools:read` permission (admin or operator role).

## Backend engine — offline unit tests (no network)

The engine is tested against fake `DnsProbe`/`TlsProbe` implementations, so these are deterministic:

```sh
cargo test -p iris-selftest
```

Expected: DNS cases (A present/absent, PTR + FCrDNS match/mismatch/absent, MX present/absent), DKIM
cases (no record / key mismatch / match), SPF cases (absent / present / multiple records), TLS
cases (trusted / expired / near-expiry warn / hostname mismatch / untrusted chain), and engine cases
(one timing-out check yields `unknown` while all others still produce results; empty category →
`nothing to check`; verdict rollup) all pass. Coverage ≥ 80% on the crate.

## API contract + RBAC

```sh
cargo test -p iris-api self_test        # handler/contract test
```

Expected: `POST /api/v1/tools/self-test` returns `200` with a `{data: SelfTestReport}` body matching
the contract for a user with `tools:read`; returns `403` for a user without it; `401` unauthenticated.

Manual smoke (against a dev API):

```sh
# with a valid session cookie
curl -s -X POST http://127.0.0.1:8080/api/v1/tools/self-test | python3 -m json.tool
```

Expect `data.verdict`, `data.generated_at`, `data.counts`, and `data.groups[*].results[*]` with each
non-`pass` result carrying a `hint`.

## Frontend

```sh
cd frontend && npm run test:unit   # SelfTest.vue render states (idle / running / report / empty)
```

Manual: log in as an operator, confirm a **Tools** section with **Self Test** appears in the
sidebar, open it, press **Run self test**, and confirm the page shows the aggregate verdict, a
timestamp, and per-category groups with per-item pass/warn/fail/unknown + observed values + hints.
Confirm a user without `tools:read` does not see the Tools → Self Test entry.

## Acceptance mapping

| Spec item | Validated by |
|---|---|
| FR-005 DNS A/PTR/FCrDNS/MX | `iris-selftest` dns_checks tests + manual report |
| FR-007 DKIM key match | `iris-selftest` dkim cases (no record / mismatch / match) |
| FR-008 SPF presence + multi-record | `iris-selftest` spf cases |
| FR-009 TLS chain/expiry/hostname | `iris-selftest` tls_checks cases |
| FR-010 per-check status + observed + hint | report invariant test (`status != pass ⇒ hint`) |
| FR-011 aggregate verdict | engine rollup test |
| FR-013 per-check isolation (SC-003) | engine timeout/one-dead-target test |
| FR-014 per-check timeout | engine timeout test |
| FR-015 read-only (SC-007) | handler reads repos only; no write path exercised |
| FR-002 RBAC (SC-006) | api 403/401 contract test |
| FR-017 nothing-to-check | engine empty-category test |
| FR-001/FR-019 Tools menu extensible | NavSidebar render + a placeholder-tolerant structure |
