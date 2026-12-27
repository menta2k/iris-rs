# Contract: Configuration history API

All under `/api/v1`, existing envelope and error codes.

## GET /kumo-config/preview — `vmta:read`

Existing fields plus `revision`, `active_version`, `changes: Difference[]`, `restart_required` and, in a cluster, `nodes: [{ "node_id", "changed", "restart_required" }]`.

## POST /kumo-config/apply — `vmta:write`

Optional body `{ "expected_revision": "...", "note": "..." }`.

- 200 adds `version` and `version_created`.
- 409 `REVISION_CHANGED` with `details.current_revision`; nothing was changed.
- Existing 409 for not leader, fenced and lint failure is unchanged.

## GET /kumo-config/versions — `vmta:read`

Paged. Items: `version`, `created_at`, `author`, `note`, `summary`, `restored_from`, `active`.

## GET /kumo-config/versions/:version — `vmta:read`

Adds `content`, `revision`, `policy_format` and, for the active version, `nodes: [{ "node_id", "adopted" }]`. 404 if unknown or pruned.

## GET /kumo-config/diff?from=127&to=128 — `vmta:read`

`from` and `to` are a version number or `pending`. Returns `{ "changes": Difference[], "policy_diff": "unified text", "notes": [] }`.

## GET /kumo-config/versions/:version/restore-plan — `vmta:read`

Returns the RestorePlan. Changes nothing.

## POST /kumo-config/versions/:version/restore

Permissions: `vmta:write`, plus `routing:write`, `dkim:write` and `webhook:write` when the plan touches those entries. Leader only.

Body `{ "base_revision": "..." }`.

- 200 `{ "revision": "...", "changes": 4, "disabled": 1, "removed": 0 }`. Not applied yet.
- 409 `REVISION_CHANGED` or `RESTORE_BLOCKED` with the obstacles.
