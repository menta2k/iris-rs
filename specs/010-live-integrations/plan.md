# Implementation Plan: Live integrations

**Branch**: `010-live-integrations` | **Date**: 2026-12-26 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `/specs/010-live-integrations/spec.md`

## Summary

Replace every placeholder that reports success. Injection submits over local SMTP so existing policy hooks apply; service control calls the adapter directly; mailbox, ACME, notification and retention jobs become real and start under the spec 009 supervisor, on the leader where only one may run. See [research.md](./research.md).

## Technical Context

**Language/Version**: Rust stable (edition 2021); Vue 3 + TypeScript.

**Primary Dependencies**: existing `hickory-resolver`, `reqwest`, `async-imap`, `instant-acme` (declared, unused). New: `lettre` (email and SMTP submission). Cloudflare is called with `reqwest`.

**Storage**: PostgreSQL/TimescaleDB, migration `0024`.

**Testing**: `cargo test` with real Postgres and Redis; GreenMail, Pebble and a mock Cloudflare API in containers; Vitest.

**Target Platform**: Linux server.

**Project Type**: Web service + SPA.

**Performance Goals**: injection of at least 200 messages per second per node, using pooled SMTP connections.

**Constraints**: default policy byte-identical; secrets encrypted and write-only; no deletion of data without confirmation on upgrade.

**Scale/Scope**: tens of mailboxes, certificates and channels.

## Constitution Check

*GATE: passed before Phase 0, re-checked after Phase 1.*

- **I. Parity**: restores injection (001 FR-044), monitoring, ACME and retention of the original. PASS.
- **II. Rust safety**: modes and statuses are enums; no `unsafe`. PASS.
- **III. Test-first**: tests first, against real protocol servers. PASS.
- **IV. REST**: contracts written; OpenAPI updated. `/service-control` changes from 202 to 200 and is recorded in the release note. PASS.
- **V. Policy**: no template change. PASS.
- **VI. Small modules**: `handlers/operations.rs` is split by topic as it is touched. PASS.
- **VII. Observability**: jobs report through spec 009 worker status; actions audited. PASS.
- **VIII. Security**: keys encrypted, webhook targets restricted, retention SQL limited to a fixed list, security review task included. PASS.

## Project Structure

### Documentation (this feature)

```text
specs/010-live-integrations/
├── spec.md  plan.md  research.md  data-model.md  quickstart.md  tasks.md
├── checklists/requirements.md
└── contracts/integrations.md
```

### Source Code (repository root)

```text
crates/iris-db/migrations/0024_live_integrations.sql
crates/iris-db/src/repo/{acme,notifications,retention}.rs   # new, split from operations.rs
crates/iris-mta/src/submit.rs            # new: pooled SMTP submission
crates/iris-acme/src/{live,dns,cloudflare}.rs   # new
crates/iris-monitoring/src/protocol.rs   # new
crates/iris-notify/                      # new crate: email and webhook
crates/iris-workers/src/{leader_only,cert_files,retention}.rs   # new
crates/iris-workers/src/{acme,monitoring}.rs
crates/iris-api/src/handlers/{integrations,certificates,notifications,retention,rbl}.rs   # new
crates/iris-api/src/handlers/{injection,kumo_config,monitoring}.rs
bin/iris/src/{integrations,workers}.rs
frontend/src/components/IntegrationBadge.vue, frontend/src/pages/operations/*
```

**Structure Decision**: one new crate, `iris-notify`, because spec 015 uses it from other crates. The rest extends existing crates.

## Complexity Tracking

No violations.
