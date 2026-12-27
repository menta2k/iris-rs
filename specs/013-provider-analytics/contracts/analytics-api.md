# API: analytics

Permission `dashboard:read`.

- `GET /analytics/providers?period=24h|7d|30d|90d&source=` → `{ data: { rows: [{ provider, name, delivered, bounced, expired, deferred, complained, delivery_rate, bounce_rate, deferral_rate, complaint_rate, few }], total: {...}, deferrals_recorded, updated_at } }`
- `GET /analytics/sources?period=&provider=` → same with `source` instead of `provider`.
- `GET /analytics/timeline?period=&provider=&source=` → `{ data: [{ at, delivered, bounced, expired, deferred, complained }] }`, hourly up to 48 h, else daily.
- `GET /analytics/reasons?period=&provider=&source=` → `{ data: [{ response, kind, count }] }`, the 20 most frequent answers with numbers and addresses removed; at most 30 days, `mail:read`.
