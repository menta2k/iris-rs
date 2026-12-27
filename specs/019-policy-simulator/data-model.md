# Data Model: Policy simulator

## policy_tests

| Field | Type | Rule |
|---|---|---|
| id | uuid | primary key |
| name | text | required, unique, at most 100 characters |
| message | jsonb | required; valid input |
| expected | jsonb | required; `decision` and optional `pool`, `route` |
| created_by, updated_at | | |

At most 200.

## Input

`sender` (may be empty), `recipient` required, `headers` (at most 100, each at most 1,000 characters), `client_ip`, `listener`, `login`, `spam_result`.

## Result

`decision` (`accepted`, `refused`, `unknown`), `code`, `text`, `route`, `queue`, `pool`, `sources: [{ name, ip, share, proxy, tls, ehlo, limits }]`, `signatures: [{ domain, selector }]`, `sender_after`, `headers_added`, `steps: [{ event, text }]`, `unknown: [name]`.
