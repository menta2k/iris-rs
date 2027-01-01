# Interface contract — Effective sending limits

## Entry and authorization

Propose GET /api/v1/sending-ips/{id}/limits with optional node_id. Require vmta:read and cluster:read for named node details. Return data with limits, allocation, observed_at, warnings and nullable usage. Use 404 for absent sources and 403 for denied scope. No counter mutation, secret URLs or simulated consumption.

## Observable behavior

- **Explain the current restriction** — Explain the controlling limit among comparable constraints and display independent constraints separately. Label shaping, absent observations and unknown values. Show used and remaining allowance only from trustworthy counters for that window.
- **Explain cluster disagreement** — Report maintenance nodes, missing snapshots, unavailable Valkey and partial rollout without claiming the saved setting is active everywhere. Provide a permission-aware link to deployment status.

## Failure and recovery

A stale reading must never imply unlimited capacity. An inactive source, no schedule and exhausted allowance are distinct. Inspection cannot restart a node or consume quota.

Use one timestamped snapshot per request. Batch adoption reads where available and avoid one remote request per table row.

Keep current server authorization and documented error codes. Avoid secret values in URLs, responses, diagnostics and audit. Preserve independent access to existing operations. Document all new fields in the generated OpenAPI contract and matching typed consumers before exposing them.
