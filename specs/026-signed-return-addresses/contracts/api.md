# API: Signed return addresses

- `GET/PUT /api/v1/global-settings`: `signed_return_addresses` (boolean, applies after `apply`). Requests without it keep the value. `400` with a reason for the refusals of the spec.
- `GET /api/v1/global-settings/return-addresses` (`settings:read`):
  `{"data": {"enabled": true, "from_file": false, "problem": null, "domains": [{"from_domain": "cars.bg", "bounce_domain": "bounce.kumo2.cars.bg", "mx": ["mx10.example.net"], "spf": "v=spf1 ip4:203.0.113.1 -all"}]}}`.
  `from_domain` is null for a domain that all mail uses.
- `POST /api/v1/tools/self-test`: `bounce_mx`, the SPF checks of each bounce domain, and `bounce_listener`.
