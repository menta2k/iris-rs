# Implementation Plan: Queue management

**Branch**: `014-queue-management` | **Date**: 2026-12-27 | **Spec**: [spec.md](./spec.md)

## Summary

A worker on every node writes its queues to PostgreSQL, keeps kumod's suspensions equal to the wanted ones, and carries out commands. The API reads and writes these tables only, so any node can answer for all.

## Technical Context

**Language**: Rust (stable), TypeScript with Vue 3 | **Storage**: PostgreSQL
**Testing**: cargo test with real PG and a fake admin API; live check on kumod | **Scale**: 10 nodes, 5,000 queues each

## Constitution Check

II typed commands, III tests first, IV existing routes extended, V policy untouched, VI worker and repository in own files, VII all actions audited, VIII `queue:read` / `queue:control`. No violations.

## Structure

```text
crates/iris-db/migrations/0029_queue_management.sql
crates/iris-core/src/queue.rs                   types, name parsing, repository trait
crates/iris-mta/src/{admin,live}.rs             duration, retry, inspect, list suspensions
crates/iris-db/src/repo/queues.rs
crates/iris-workers/src/queues.rs               on every node
crates/iris-api/src/handlers/queues.rs
frontend/src/{services/queues.ts,pages/operations/Queues.vue}
```
