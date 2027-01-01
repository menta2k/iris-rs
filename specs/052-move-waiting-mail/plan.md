# Implementation Plan: Move waiting mail to another group

**Branch**: `052-move-waiting-mail` | **Spec**: [spec.md](spec.md) | **Research**: [research.md](research.md)

## Summary

A fifth queue action, "move", on the existing path for queue actions: the API stores one command per node, each node's worker carries it out against its KumoMTA and reports. New are the checks before, the counting after, a table of moves, and the dialog on the Queues page.

## Technical Context

Rust workspace (axum, sqlx, tokio), Vue 3 + TypeScript. PostgreSQL. No policy change, no new policy format, no Apply.

## Constitution Check

- Small modules: new files `iris-core/src/queue_move.rs`, `iris-api/src/handlers/queue_move.rs`, `iris-db/src/repo/queue_moves.rs`, `frontend/src/components/QueueMoveDialog.vue`.
- Tests first; storage tests against real PostgreSQL.
- RBAC server-side (`queue:control`), audit entry per move, input bounded and checked at the API.
- No secrets involved.

## Structure

- `iris-core`: `QueueCommandKind::Move`; `queue_move` (what can be moved and why not, targets, counting, reason text).
- `iris-mta`: `MtaCommand::MoveQueue`, `RebindRequest::move_to`; exact count of one queue.
- `iris-workers`: the node counts what waits, asks KumoMTA to move it and reports `found`.
- `iris-db`: migration 0048; `queue_moves` repository; count of `AdminRebind` events of a move.
- `iris-api`: options, move, list; audit.
- `frontend`: row action and dialog, "Move by provider", list of recent moves.

## Phases

1. Core and KumoMTA request (tests: body, names, targets).
2. Node worker (tests with the fake KumoMTA).
3. Storage and API (contract tests).
4. Frontend.
5. Trial against real KumoMTA (quickstart), review, docs.

## Not built

User story 5 (moving in parts).
