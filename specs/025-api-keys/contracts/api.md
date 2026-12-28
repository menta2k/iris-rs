# Contract: API keys

A key is used as `Authorization: Bearer iris_…` on every endpoint that takes a session. Wrong, expired or revoked: 401.

| Request | Who | Answer |
|---|---|---|
| `GET /auth/api-keys` | session | `data`: own keys |
| `POST /auth/api-keys` `{name, expires_in_days?}` | session | 201, `data` with `key` (only here) |
| `DELETE /auth/api-keys/{id}` | session | 204; 404 if it is not an own key |
| `GET /users/{id}/api-keys` | `user:read` | `data` |
| `DELETE /users/{id}/api-keys/{key_id}` | `user:write`; for owners `*` | 204 |

With a key these give 403: all of `/auth/api-keys`, `/auth/password`, `/auth/mfa/*` except `verify`, and `POST /users/{own id}/password`.

400: bad name or expiry, more than 20 keys. 409: name in use.
