# Data model: LMTP delivery for inbound routes

## inbound_routes (existing table)

| Field | Change | Rule |
|-------|--------|------|
| `kind` | new allowed value `lmtp` (was `maildir`, `forward`, `webhook`) | required |
| `destination` | for `lmtp`: `host:port` | host: a DNS name or an IPv4/IPv6 address (IPv6 in brackets), at most 253 characters, no spaces or control characters; port: 1–65535, required, no default |
| `lmtp_mailbox` | new, text, NOT NULL DEFAULT `address` | `address` (full address) or `user` (part before `@`); read only for kind `lmtp`; see research.md R4 |

Unchanged: `domain`, `match_kind`, `spam_scan`, `enabled`, `webhook_sign`, `webhook_secret_enc`.

`webhook_sign` must be false for kind `lmtp`.

## LmtpTarget (value, not stored)

`host` + `port`, parsed from `InboundRoute.destination` when the kind is `lmtp`. Parsing fails with a message naming the fault ("port is missing", "port must be 1–65535", "host is not valid").

## Snapshot / policy

The resolved inbound route carries `lmtp_mailbox` only for kind `lmtp` and only when it is not `address`, so existing snapshots, revisions and Config History entries do not change.

## Migration 0048

- drop and re-add the check constraint on `inbound_routes.kind` including `lmtp` (if the kind is constrained in the schema; otherwise validation stays in the API);
- `ALTER TABLE inbound_routes ADD COLUMN lmtp_mailbox text NOT NULL DEFAULT 'address'` with a check on the two values.

## As built

No `lmtp_mailbox` column and no migration (research.md, Outcome R4): the route only gains the kind `lmtp` with `destination` = `host:port`. Policy format 8 when such a route exists.
