# Implementation Plan — Close admin console gaps

**Spec Kit feature** 020-close-admin-gaps · **Git branch at drafting** 019-policy-simulator · **Date** 2026-12-27

**Input** [Feature specification](spec.md)

## Summary

Deliver five independently verifiable increments. Start with credential and role management. Add storage-backed search and consistent paging, then configuration actions, evidence and monitor settings, and resilient live mail. Each increment ships tests and contract updates. Finish with automated drift detection across all five.

## Technical Context

| Area | Decision |
| --- | --- |
| Language and platform | Stable Rust on Linux, Vue 3 and TypeScript in modern browsers |
| Dependencies | Axum, Tokio, SQLx, utoipa, Vue Router, Pinia, fetch and existing Pager |
| Storage | PostgreSQL/TimescaleDB and Redis. No planned schema change |
| Testing | Cargo, iris-testkit, Vitest, Vue Test Utils, Playwright, existing CI |
| Project type and scope | Admin web application, nine paginated lists, five stories |
| Performance | One page per list request, no full client scans, single stream, 30 s maximum retry delay. Inspect query plans on representative volumes before adding indexes |
| Constraints | Preserve no-query behavior, existing permission names, encrypted storage, stub operation and explicit policy Apply |

## Constitution Check

| Principles | Before design | After design |
| --- | --- | --- |
| I, IV parity and contracts | Map each review finding to a story and existing route | Pass. [Interface matrix](contracts/admin.md) links operations to roles. Publish typed schemas and verify served claims against real responses |
| II, VI safe focused modules | Typed boundaries and explicit errors | Pass. Extend traits, bind SQL, extract list and dialog logic, keep files below 800 lines and functions focused. No unsafe code |
| III test first | Red before green for every slice | Pass. Unit, storage integration and HTTP/browser tests precede changes. Require ≥80% coverage without regression |
| V deterministic policy | Keep preview and Apply separate | Pass. Only saved configuration changes. Verify preview and unchanged active version |
| VII, VIII audit and access | Review permission checks, audit paths and secret handling | Pass by design. Restrict stream access, preserve last-owner protection, audit uncovered actions, review redaction and denied requests before release |

Implementation must supply test, coverage and security review evidence. No exceptions requested.

## Project Structure

### Documentation (this feature)

[Research](research.md) records alternatives. [Data model](data-model.md) defines constraints. [Contracts](contracts/admin.md) define the client boundary. [Quickstart](quickstart.md) covers verification. [Tasks](tasks.md) track delivery.

### Source Code (repository root)

- `crates/iris-core/src/{model,repo,probe}.rs` and `crates/iris-db/src/repo/` own search criteria, typed repository methods and ordered SQL. Keep unrelated callers compatible through existing unfiltered methods or explicit empty criteria.
- `crates/iris-auth/src/` and `crates/iris-api/src/{handlers,routes.rs}` own validation, authorization, audit and OpenAPI. Reuse existing routes. Extend affected schemas alongside each story.
- `frontend/src/services/` separates typed reads and mutations. Keep listResource for unpaged consumers. Extract reusable logic in `frontend/src/composables/` and focused controls in `frontend/src/components/`. Keep screen composition in `frontend/src/pages/`.
- `crates/iris-db/tests/`, `crates/iris-api/tests/`, `frontend/tests/` and `frontend/e2e/` cover storage, HTTP and UI behavior. CI checks the served contract with isolated fixtures.

## Delivery and rollback

Deploy compatible query support and validation before the new client. Verify old clients without q, then expose the new UI. Roll back the client first if totals, actions or recovery fail. Keep validation and access protections in place. A rollback does not undo saved changes or recover deleted records.
