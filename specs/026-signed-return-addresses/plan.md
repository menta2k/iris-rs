# Implementation Plan: Signed return addresses for the whole cluster

**Branch**: `026-signed-return-addresses` | **Date**: 2026-12-28 | **Spec**: [spec.md](./spec.md)

## Technical Context

Rust (axum, sqlx/PostgreSQL), minijinja policy template, Vue 3 + TypeScript. No new service.

| Part | Where |
|---|---|
| Pattern rules, secret repository trait | `crates/iris-core/src/return_address.rs` |
| Switch and secret | migration `0038_signed_return_addresses.sql`, `crates/iris-db/src/repo/{operations,config_catalog,return_address}.rs` |
| Policy | `crates/iris-policy/src/apply.rs`, `templates/return_address.lua.jinja` |
| Secret file per node, recognising bounces | `crates/iris-workers/src/return_address.rs`, `dsn.rs`, `fbl.rs` |
| Settings, DNS records, self-test | `crates/iris-api/src/handlers/{operations,return_address,self_test}.rs`, `crates/iris-selftest/src/dns.rs` |
| UI | `frontend/src/pages/operations/Operations.vue`, `components/ReturnAddressRecords.vue` |

## Constitution Check

- **I Parity**: Go has the pattern and makes the secret itself; this closes the gap.
- **III Test-first**: core, policy, worker and contract tests before the code.
- **V Policy**: template with escaped values and lint; unchanged when unused (FR-006).
- **VIII Security**: AES-GCM at rest, file as for DKIM keys, never an empty secret.

Passes.
