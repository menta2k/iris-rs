# Contract: Runtime reliability API

All under `/api/v1`, existing `{ "data": ... }` envelope and error codes.

## GET /workers

Permission `worker-logs:read`.

```json
{ "data": {
  "workers": [{
    "node_id": "iris-1", "worker": "log-stream", "state": "running",
    "stalled": false, "heartbeat_at": "2026-12-26T22:00:00Z",
    "last_success_at": "2026-12-26T21:59:58Z", "restarts": 0,
    "last_error": null, "started_at": "2026-12-26T20:00:00Z"
  }],
  "streams": [{
    "stream": "iris.mail.events", "waiting": 12, "unacknowledged": 3,
    "oldest_age_secs": 4, "dead_lettered": 0
  }],
  "streams_error": null,
  "healthy": false
} }
```

- `waiting` is `null` when the server cannot report it.
- If Redis is unreachable the call still returns 200, with `streams: []` and a reason in `streams_error`.
- `healthy` is false if any worker is stalled or waiting, or `streams_error` is set.

## GET /global-settings

Adds `applies`, a map from setting to `live` (within 10 seconds) or `apply` (needs Apply config).

## PUT /global-settings

Body unchanged. New: 400 for values outside `data-model.md` GlobalSettings, and an audit entry `global_settings.update` with old and new values.

## GET /dashboard/summary

Adds `workers_healthy: boolean`.

## GET /metrics

- `iris_worker_up{node,worker}` 0 or 1
- `iris_worker_restarts_total{node,worker}`
- `iris_stream_waiting{stream}`, `iris_stream_unacknowledged{stream}`, `iris_stream_oldest_age_seconds{stream}`
- `iris_suppression_sync_pending`

Existing `iris_buffer_*` metrics are kept.
