# API: suppressions, bounce rules, domains

- `GET /suppressions?search=&source=&state=active|expired&page=` (`suppression:read`): as before, filtered.
- `GET /suppressions/lookup?address=` → `{ data: { address, suppressed, entries: [...], cause: { at, response, kind } | null, soft_bounces: { count, last_at } | null, recent: [...] } }`. `cause` and `recent` need `mail:read`.
- `POST /suppressions/import?replace=false` (`suppression:write`), body `text/csv` up to 20 MB → `{ data: { added, unchanged, updated, refused, errors: [{ line, reason }] } }`.
- `GET /suppressions/export?...` → `text/csv`, streamed.
- `GET|POST /bounce-rules`, `PATCH|DELETE /bounce-rules/{id}`, `PUT /bounce-rules/order`, `POST /bounce-rules/test { response }` → `{ data: { rule, action, explanation } }`. `POST /bounce-rules/reset` is removed.
- `GET /domains/health` (`dkim:read`), `POST /domains/{domain}/check` (`dkim:write`), `GET /domains/{domain}/health/changes`.
- `POST /dkim-domains/{id}/rotation { selector? }`, `POST .../rotation/switch` (409 `NOT_PUBLISHED`), `DELETE .../rotation` (`dkim:write`).
