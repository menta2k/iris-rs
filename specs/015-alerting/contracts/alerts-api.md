# API: alerts

`alerts:read` (all roles that read the dashboard) and `alerts:write` (owner, operator).

- `GET|POST /alerts/rules`, `PATCH|DELETE /alerts/rules/{id}`, `GET /alerts/kinds` (kinds with their parameters).
- `GET /alerts/incidents?state=&severity=&page=`, `GET /alerts/incidents/{id}` → incident, events, and `context: [{ at, kind: config_version|deployment|maintenance, text, version? }]` from 24 h before to the end.
- `POST /alerts/incidents/{id}/acknowledge`, `POST /alerts/incidents/{id}/notes { text }`.
- `GET|POST /alerts/silences`, `DELETE /alerts/silences/{id}`.
- `GET /alerts/summary` → numbers of open incidents by severity, for the header.
- Webhook body adds `incident`: `{ id, rule, subject, severity, state, value, started_at }`.
