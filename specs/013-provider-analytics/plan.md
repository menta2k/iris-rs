# Implementation Plan: Provider analytics

**Branch**: `013-provider-analytics` | **Date**: 2026-12-27 | **Spec**: [spec.md](./spec.md)

## Summary

The provider is decided when an event is stored. An hourly statistics table is recomputed by a job on the leader for the hours that changed. Pages and dashboard read it.

## Technical Context

**Language**: Rust (stable), TypeScript with Vue 3 | **Storage**: PostgreSQL with TimescaleDB
**Testing**: cargo test with real PG, vitest | **Scale**: 10 million messages in 90 days

## Constitution Check

II closed list of providers, III tests first, IV `/analytics` in OpenAPI, V policy untouched, VI own modules, VII worker is listed with its health, VIII `dashboard:read`. No violations.

## Structure

```text
crates/iris-db/migrations/0028_provider_statistics.sql
crates/iris-core/src/{provider,analytics}.rs     classification; rates
crates/iris-db/src/repo/{analytics,dashboard}.rs
crates/iris-workers/src/statistics.rs            leader job, every minute
crates/iris-api/src/handlers/analytics.rs
frontend/src/{services/analytics.ts,pages/Providers.vue,components/RateTable.vue}
```
