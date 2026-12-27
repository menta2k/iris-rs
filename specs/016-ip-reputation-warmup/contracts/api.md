# API: warm-up and sending IPs

- `GET|POST /warmup-schedules`, `PATCH /warmup-schedules/{id}`: fields of the data model. `POST .../{id}/start|pause|resume`, `DELETE`. `start` returns `warnings` (`ONLY_SOURCE_IN_GROUP`, `NEEDS_APPLY`). 409 `SHAPING_ACTIVE`.
- `GET /warmup-schedules/{id}/events`; `POST /warmup-schedules/plan { target, days }` → proposed plan.
- `GET /warmup/stats` additionally returns `daily_limit`, `sent_today`.
- `GET /sending-ips` (`vmta:read`) → per VMTA: `state`, `reasons`, rates of 24 h, `listed_on`, warm-up.
- `GET /sending-ips/{vmta_id}?period=` → plus per provider, reverse DNS, warm-up events; `POST /sending-ips/{vmta_id}/check` (`vmta:write`).
