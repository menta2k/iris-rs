# Implementation Plan: Default route

**Branch**: `027-default-route` | **Date**: 2026-12-28 | **Spec**: [spec.md](./spec.md)

- **Storage**: `global_settings.default_vmta_id` / `default_vmta_group_id` (migration 0039), at most one set. References instead of a name, so that a rename does not break it.
- **Policy**: the fallback is in `get_queue_config`, the one place that all mail passes when it is sent. A meta value at reception would miss the HTTP API and what is queued already. Only with a pinned group it is also chosen at reception, where pinning happens.
- **Snapshot**: `global.default_route`, left out of the JSON when empty; such a snapshot needs policy format 3.
- **API**: `GET`/`PUT /api/v1/default-route`, `{"egress_pool": "name" | null}`.
- **UI**: on the page of the routing rules, because it is their last rule.

## Constitution Check

Tests first, output unchanged by default, permission checked on the server, names escaped with `lua_str`: pass.
