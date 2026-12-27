# Implementation Plan: Domain health and suppression center

**Branch**: `018-domain-health-suppressions` | **Date**: 2026-12-27 | **Spec**: [spec.md](./spec.md)

## Summary

Extend the suppression repository with search, bulk import and explanation; put own bounce rules in front of `bounce_fault`; run the existing DNS checks on a schedule; add a second, pending key to a DKIM domain.

## Technical Context

**Language**: Rust (stable), TypeScript with Vue 3 | **Storage**: PostgreSQL, Redis lookup kept in step by 009
**New dependency**: `csv`, `regex` (already used)
**Testing**: cargo test with real PG and Redis, fake DNS | **Scale**: 1 million suppressions

## Constitution Check

II closed actions; regex without backtracking, III tests first, IV existing routes extended, V DKIM as before, VI own modules, VII audited by numbers, VIII keys encrypted, CSV formulas neutralised. No violations.

## Structure

```text
crates/iris-db/migrations/0031_domain_health.sql
crates/iris-core/src/{bounce_rule,suppression_import,domain_health}.rs
crates/iris-db/src/repo/{suppression,bounce_rules,domain_health,dkim}.rs
crates/iris-workers/src/{settings,domain_health}.rs
crates/iris-api/src/handlers/{suppressions,bounce_rules,domain_health,dkim}.rs
frontend/src/pages/domain-safety/{Suppressions,DomainHealth}.vue, pages/operations/BounceRules.vue
```
