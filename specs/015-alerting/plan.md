# Implementation Plan: Alerting and incidents

**Branch**: `015-alerting` | **Date**: 2026-12-27 | **Spec**: [spec.md](./spec.md)

## Summary

A job on the leader reads the conditions every 30 seconds, a pure state machine decides what happens to each incident, and notifications go through an outbox table so that each is sent once and repeated on failure.

## Technical Context

**Language**: Rust (stable), TypeScript with Vue 3 | **Storage**: PostgreSQL
**Testing**: cargo test with real PG and a recording notifier | **Scale**: 100 rules, 1,000 subjects

## Constitution Check

II rule parameters as an enum with validation, III state machine tested first, IV `/alerts` in OpenAPI, V policy untouched, VI one file per group of conditions, VII incidents are the record, VIII own permissions `alerts:read`, `alerts:write`; texts contain no secrets. No violations.

## Structure

```text
crates/iris-db/migrations/0032_alerting.sql
crates/iris-core/src/alert.rs               rules, validation, state machine
crates/iris-db/src/repo/{alerts,alert_conditions}.rs
crates/iris-workers/src/alerts.rs           evaluate; send
crates/iris-api/src/handlers/alerts.rs
frontend/src/pages/operations/{Alerts,AlertRules,Incident}.vue
```
