# Implementation Plan: Configuration history, comparison and restore

**Branch**: `011-config-history` | **Date**: 2026-12-26 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `/specs/011-config-history/spec.md`

## Summary

Use the existing publish checksum as a revision that Apply must match, save each applied snapshot as an immutable version, compare snapshots by entry, and restore by writing a version back into the catalog for normal review and apply. See [research.md](./research.md).

## Technical Context

**Language/Version**: Rust stable (edition 2021); Vue 3 + TypeScript.

**Primary Dependencies**: existing stack. New: `similar` (text diff).

**Storage**: PostgreSQL, migration `0025`.

**Testing**: `cargo test` with real Postgres; property tests for diff and restore; Vitest.

**Target Platform**: Linux server.

**Project Type**: Web service + SPA.

**Performance Goals**: preview under 1 second with 500 entries and 10 nodes.

**Constraints**: policy byte-identical; reconcile path unchanged; no secrets in versions; existing API clients keep working.

**Scale/Scope**: 200 versions of up to about 200 KB.

## Constitution Check

*GATE: passed before Phase 0, re-checked after Phase 1.*

- **I. Parity**: additive; an apply without a revision still works. PASS.
- **II. Rust safety**: `Revision` and `VersionId` newtypes; diff is pure. PASS.
- **III. Test-first**: tests first, including concurrency and round trip. PASS.
- **IV. REST**: contract written; OpenAPI updated. PASS.
- **V. Policy**: directly strengthens "previewable and reversible"; renderer unchanged. PASS.
- **VI. Small modules**: diff, restore and versions are separate files. PASS.
- **VII. Observability**: versions, authors and refusals recorded. PASS.
- **VIII. Security**: restore needs every relevant write permission; secret scan test. PASS.

## Project Structure

### Documentation (this feature)

```text
specs/011-config-history/
├── spec.md  plan.md  research.md  data-model.md  quickstart.md  tasks.md
├── checklists/requirements.md
└── contracts/config-history.md
```

### Source Code (repository root)

```text
crates/iris-db/migrations/0025_config_history.sql
crates/iris-db/src/repo/{config_versions,config_restore}.rs   # new
crates/iris-policy/src/{diff,restore_plan,node_identity}.rs   # new
crates/iris-policy/src/{apply,snapshot}.rs
crates/iris-workers/src/config_reconcile.rs     # uses the shared node_identity
crates/iris-api/src/handlers/config_versions.rs # new
crates/iris-api/src/handlers/kumo_config.rs
frontend/src/pages/operations/{KumoConfig,ConfigHistory}.vue
frontend/src/components/ConfigDiff.vue
```

**Structure Decision**: comparison and planning are pure code in `iris-policy`; writes are in `iris-db`.

## Complexity Tracking

No violations.
