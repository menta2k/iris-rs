# Implementation Plan: API keys

**Branch**: `025-api-keys` | **Date**: 2026-12-28 | **Spec**: [spec.md](./spec.md)

## Technical Context

Rust (axum, sqlx/PostgreSQL), Vue 3 + TypeScript. No new external service.

| Part | Where |
|---|---|
| Making and hashing keys | `crates/iris-auth/src/api_key.rs` |
| Entity and repository trait | `crates/iris-core/src/api_key.rs` |
| Table `api_keys`, repository | migration `0037_api_keys.sql`, `crates/iris-db/src/repo/api_keys.rs` |
| Recognising a key, session-only operations | `crates/iris-api/src/auth.rs` |
| Naming the key in the audit log | `crates/iris-api/src/key_audit.rs` |
| Endpoints | `crates/iris-api/src/handlers/api_keys.rs` |
| Own keys; keys of a user | `frontend/src/pages/security/ApiKeys.vue`, `components/ApiKeyTable.vue`, `Users.vue` |

## Constitution Check

- **I Parity**: an addition; nothing is taken away.
- **III Test-first**: contract tests against PostgreSQL before the handlers.
- **V Policy**: does not change.
- **VII Audit**: FR-008.
- **VIII Security**: "API keys MUST be encrypted at rest". These are only compared, never needed again, so they are hashed, which is stronger: not even the server key recovers them.

Passes.
