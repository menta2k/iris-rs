# Implementation Plan: IP reputation and adaptive warm-up

**Branch**: `016-ip-reputation-warmup` | **Date**: 2026-12-27 | **Spec**: [spec.md](./spec.md)

## Summary

The policy gives each warming source a selection limit whose value it reads from Redis. A job on the leader sets the value from the plan and the signals. IP health is checked by the same job and shown with the statistics of 013.

## Technical Context

**Language**: Rust (stable), TypeScript with Vue 3 | **Storage**: PostgreSQL, Redis
**Testing**: cargo test with real PG and Redis; live check on kumod | **Scale**: 200 sending IPs

## Constitution Check

II plan validated, III tests first, IV existing warm-up routes extended, V nothing rendered without a schedule, VI own modules, VII every change recorded, VIII `vmta:read` / `vmta:write`. No violations.

## Structure

```text
crates/iris-db/migrations/0033_ip_reputation.sql
crates/iris-core/src/{warmup,ip_health}.rs      plan, daily limit, decision; state
crates/iris-dns-lists (moved from handlers/rbl.rs into iris-selftest/src/blocklist.rs)
crates/iris-policy/src/templates/policy.lua.jinja
crates/iris-db/src/repo/{warmup,ip_health}.rs
crates/iris-workers/src/{warmup,ip_health}.rs
crates/iris-api/src/handlers/{warmup,ip_health}.rs
frontend/src/pages/outbound/{Warmup,SendingIp}.vue
```
