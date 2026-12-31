# API contract: onboardings

All under `/api/v1`. Errors use the existing envelope. `:domain` is the normalised domain.

- `GET /onboardings` — `dkim:read`. List: `domain, state, pool, started_by, started_at, updated_at`.
- `POST /onboardings` `{ "domain": "example.com" }` — `dkim:write`. Body may carry `selector`. Creates the onboarding (201) and generates the DKIM key pair inside Iris if the domain has none (no key material is accepted), or returns the existing onboarding (200). 400 for what is not a domain name. A domain without DNS records is accepted: a new sending subdomain has none yet.
- `GET /onboardings/:domain` — `dkim:read`. `onboarding` (without the token), `steps` (12 step states), `next_step`, `records` (DNS records to publish with their state), `dkim`, `pending_changes`. The DNS is looked up on every call, so this is also "check again".
- `PATCH /onboardings/:domain` `{ pool?, listeners?, test_recipient?, skipped? }` — `routing:write`. Setting `pool` creates or updates the wizard's routing rule (off).
- Replacing the key of a domain that has one is not part of the wizard: it links to Domain Health, where the existing replacement flow is.
- `POST /onboardings/:domain/simulate` — `tools:read`. The simulator's result for a message of the domain on the saved configuration. Before activation the message carries the test token, so it takes the route the real test takes; the token is not in the result.
- `POST /onboardings/:domain/test` `{ "recipient"? }` — `routing:write`. Sends one test (202); 409 `APPLY_FIRST` while changes are not applied; 422 `TOO_MANY_TESTS` over 5 per hour, `SUPPRESSED` for a suppressed recipient, `REFUSED` if the mail server refuses it.
- `GET /onboardings/:domain/tests` — `mail:read`. The last 5 tests with their `fate`: `status, answer, cause, source, at`, and `recipient, node, sent_by, sent_at`.
- `POST /onboardings/:domain/activate` — `routing:write` and `vmta:write`. 409 `STEPS_MISSING`, naming the steps, when a required step is not done.
- `DELETE /onboardings/:domain` `{ "remove": ["rule", "dkim"] }` — `routing:write` (+ `dkim:write` for `dkim`). Abandons; removes only what the wizard created and what is named.

Routing rules: `match_type: "sender_domain"` with `match_sender_domain` on the existing `/routing-rules` resource.
