# Contract: Live integrations API

All under `/api/v1`, existing envelope and error codes.

## GET /integrations — `settings:read`

```json
{ "data": [
  { "name": "mailbox", "mode": "live", "reason": null },
  { "name": "certificates", "mode": "disabled", "reason": "no ACME account configured" },
  { "name": "notifications", "mode": "disabled", "reason": "no channel configured" },
  { "name": "event_processors", "mode": "disabled", "reason": "not connected yet" }
] }
```

Actions on a disabled integration return 409 with the reason. Simulated results carry `"simulated": true`.

## POST /inject — injection credential in the body

Adds optional `sender`. `message` becomes required.

| Status | Meaning |
|---|---|
| 202 | `{ "accepted": true, "recipients": 2, "rejected": [{ "address": "...", "reason": "550 ..." }] }` |
| 400 | missing message, sender or recipients |
| 401 | invalid or disabled credential |
| 422 | every recipient permanently rejected |
| 503 | mail server unavailable or temporary failure; safe to retry |

## POST /service-control — `service:control`

Body unchanged. 200 with `{ "status": "done", "action": "reload", "node_id": "iris-1", "summary": "..." }`. 502 if the hook fails. 409 if no hook is configured.

## POST /tools/rbl-check — `dashboard:read`

`{ "ip": "...", "listed": true | false | null, "lists": [{ "zone": "...", "result": "listed" | "not_listed" | "unknown", "detail": "..." }] }`. `listed` is null when no list says listed and at least one is unknown.

## Certificates — `settings:read` / `settings:write`

- `POST /acme/certificates` `{ domain, dns_provider_id }` → 202, status `pending`.
- `POST /acme/certificates/:id/renew` → 202.
- `GET /acme/certificates` adds `last_error`, `next_attempt_at`, `fingerprint`, `cert_path`, `key_path`.
- `GET|PUT /acme/account` `{ email, directory_url }`.
- `GET|POST /dns-providers` `{ name, driver: "cloudflare", api_token }`, `DELETE /dns-providers/:id`; 409 if in use. The token is write-only.
- `POST /dns-providers/:id/test` → the zones the token can see, or the reason it was refused.

## Notifications — `settings:read` / `settings:write`

- `GET|POST /notification-channels`, `PUT|DELETE /notification-channels/:id`.
- `POST /notification-channels/:id/test` → 200 with the receiver's answer, 502 with its error.
- `POST /system-monitor/test` sends to all enabled channels.

## Retention — `settings:write`

- `GET /retention/state` (`settings:read`).
- `POST /retention/confirm` → 204.
- `POST /retention/run` → 200 with `last_result`; 409 if not confirmed.

## Mailboxes — `monitoring:write`

- `POST /monitoring/accounts/:id/verify` → `{ "verified": false, "reason": "authentication failed" }`.
- `POST /monitoring/probes` returns status `queued`.
