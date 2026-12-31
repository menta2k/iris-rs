# API contract: inbound routes with LMTP

Permissions as for the resource today: `inbound:read` to list, `inbound:write` to change and to test.

## POST /api/v1/inbound-routes, PATCH /api/v1/inbound-routes/{id}

New accepted value and field:

```json
{ "domain": "example.test", "match_kind": "domain", "kind": "lmtp",
  "destination": "mail.internal.test:24", "lmtp_mailbox": "address",
  "spam_scan": "tag", "enabled": true }
```

- `201` / `200` with the route; it includes `lmtp_mailbox` for kind `lmtp`.
- `422 VALIDATION`: destination without a port, port out of range, host not valid, `lmtp_mailbox` not `address` or `user`, `webhook_sign` true with kind `lmtp`.
- Routes of the other kinds are answered exactly as before (no new field).

## POST /api/v1/inbound-routes/{id}/test

Tries the stored destination of an LMTP route from the node that serves the request. No body.

- `200`: `{ "data": { "ok": true, "greeting": "220 mail.internal.test Dovecot ready.", "millis": 12 } }`
- `200`: `{ "data": { "ok": false, "reason": "connection refused" } }` (also: `timed out after 10 s`, `the server did not answer as an LMTP server`, `the name does not resolve`)
- `404`: no such route. `409 NOT_LMTP`: the route has another kind.

## Kumo config apply

- `409 KUMOMTA_TOO_OLD` when an enabled LMTP route exists and the node's KumoMTA is older than 2025.01.23.

## Self Test

A check per enabled LMTP route, named by the route's domain: passes when the server answers `LHLO`, fails with the reason above.

## As built

- Permissions are `webhook:read` / `webhook:write` (what inbound routes use), not `inbound:*`.
- Validation errors are `400 VALIDATION`, as elsewhere in this API.
- No `lmtp_mailbox` field. No `KUMOMTA_TOO_OLD`.
- Self Test check: category Routing, name "Mailbox server (LMTP)", label `<domain> to <host:port>`.
