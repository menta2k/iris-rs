# Data model: API keys

`api_keys`

| Field | Type | Rule |
|---|---|---|
| `ApiKey.id` | uuid | |
| `ApiKey.user_id` | uuid | the user; keys go with them |
| `ApiKey.name` | text | 1–100 characters, trimmed, no control characters, unique per user |
| `ApiKey.hint` | text | first 9 characters of the key |
| `ApiKey.key_hash` | bytea | SHA-256, unique; never leaves the database |
| `ApiKey.created_at` | timestamptz | |
| `ApiKey.expires_at` | timestamptz, null | null = never; at creation 1–3650 days ahead |
| `ApiKey.last_used_at` | timestamptz, null | to the minute |

At most 20 per user. Revoking deletes the row; the audit log remembers it.
