# Implementation Plan: Message timeline

**Branch**: `012-message-timeline` | **Date**: 2026-12-27 | **Spec**: [spec.md](./spec.md)

## Summary

A new hypertable `mail_events` holds what is not a final result. `mail_records` stays one row per message. The timeline joins both with bounce messages and complaints. A global setting makes the policy send receptions and retries too.

## Technical Context

**Language**: Rust (stable), TypeScript with Vue 3
**Storage**: PostgreSQL with TimescaleDB; Redis stream (unchanged)
**Testing**: cargo test with real PG and Redis, vitest, live check on kumod
**Constraints**: default policy byte-identical; ingest stays one statement per event
**Scale**: 1 million messages a day, 90 days

## Constitution Check

| Principle | How |
|---|---|
| II Safety | Closed list of event types; unknown types stay results, as today |
| III Test first | Each story starts with failing tests |
| IV REST | `/messages`, in OpenAPI |
| V Deterministic policy | Setting off renders and serialises nothing; golden test |
| VI Small modules | New files `message_event.rs`, `messages.rs` |
| VII Observability | Setting change is audited |
| VIII Security | `mail:read`; bound parameters only |

No violations.

## Structure

```text
crates/iris-db/migrations/0027_message_events.sql
crates/iris-core/src/message_event.rs        types, event key, which events are final
crates/iris-core/src/logrecord.rs            more fields, precise time
crates/iris-db/src/repo/messages.rs          store, search, timeline, estimate
crates/iris-workers/src/log_stream.rs        routes events
crates/iris-policy/src/templates/policy.lua.jinja  filter follows the setting
crates/iris-api/src/handlers/messages.rs
frontend/src/{services/messages.ts,components/MessageTimeline.vue,pages/operations/Messages.vue}
```

**Order**: foundation, US1, US2, US3, polish.
