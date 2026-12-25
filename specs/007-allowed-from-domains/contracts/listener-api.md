# API Contract Delta: Listener — `allowed_from_domains`

This feature adds one optional field to the existing listener resource. No new endpoints.

## Affected endpoints (existing)

- `GET  /api/v1/listeners` — list listeners
- `POST /api/v1/listeners` — create listener
- `PATCH /api/v1/listeners/:id` — update listener

RBAC unchanged: read via `OutboundRead`, create/update via `OutboundWrite` (reuse existing listener
permissions; FR-010). Response envelope unchanged (`{ "data": ... }`).

## Request body delta (`ListenerBody`)

New optional field (defaults to `[]` when omitted — preserves current behavior):

```jsonc
{
  "name": "submission-587",
  "kind": "submission",
  "bind": "0.0.0.0",
  "port": 587,
  "hostname": "mx.example.com",
  "relay_allowlist": ["10.0.0.0/8"],
  "tls_enabled": true,
  "tls_cert_path": "/opt/kumomta/etc/tls/mx.pem",
  "tls_key_path": "/opt/kumomta/etc/tls/mx.key",
  "require_auth": true,
  "max_message_size": 0,
  "enabled": true,

  "allowed_from_domains": ["example.com", "example.net"]   // NEW — optional; omitted ⇒ []
}
```

### Validation (boundary — FR-009, R7)

- `allowed_from_domains` is a list of strings; each entry MUST be a syntactically valid domain:
  non-empty after trim, length ≤ 253, no whitespace, no `@`, valid domain labels/charset. Stored
  lower-cased.
- A non-empty `allowed_from_domains` on a listener with `kind != "submission"` is rejected as a
  configuration error.
- On any invalid entry, the request is rejected with the standard boundary validation error
  (HTTP 400, consistent error envelope) and nothing is persisted.

### Response body delta

`GET`/`POST`/`PATCH` listener responses include `allowed_from_domains` (always present; `[]` when
unset), rendered by `listener_json` in `outbound.rs`.

## Contract test expectations (`crates/iris-api/tests/contract/outbound.rs`)

1. Create a submission listener with `allowed_from_domains: ["example.com"]` → 2xx; GET returns the list
   (lower-cased, as stored).
2. Create/update with a malformed entry (e.g. `"cars .bg"`, `"a@b"`, `""`) → 400, not persisted.
3. Create an inbound-mx listener with a non-empty `allowed_from_domains` → 400 (config error).
4. Create a submission listener omitting the field → 2xx; GET returns `[]`; rendered policy unchanged
   vs. the same listener before this field existed (byte-identical default).

## OpenAPI

Update the listener schema in the OpenAPI contract (and the frontend client types in
`frontend/src/pages/outbound/resources.ts`) to add `allowed_from_domains: string[]` with the
validation notes above, keeping the contract in sync with the implementation (constitution IV).
