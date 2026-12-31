# Data Model: Sending Domain Onboarding Wizard

## domain_onboardings (new)

- `domain` text, primary key; lower case, validated as a domain name
- `state` text: `in_progress` | `active` | `abandoned`
- `pool` text, nullable: the chosen VMTA group (name, as routing rules store it)
- `listeners` uuid[]: listeners whose Allowed From list gets the domain on activation
- `test_recipient` text, nullable
- `skipped` text[]: subset of `dmarc`, `bounce_domain` (consciously skipped)
- `created_dkim` boolean: the wizard generated the key
- `created_rule` uuid, nullable: the routing rule the wizard made
- `test_token` text: 32 hex characters, random; never returned by the API
- `started_by`, `started_at`, `activated_by`, `activated_at`, `updated_at`

Rules: one row per domain (FR-001). `abandoned` rows may be restarted (state back to `in_progress`, new token). No secret is stored (FR-023).

## onboarding_tests (new)

- `id` uuid, `domain` → `domain_onboardings`, `message_id` text, `recipient` text, `node` text, `sent_by`, `sent_at`
- Kept: the last 20 per domain. Rate limit: 5 per domain per hour (FR-015), counted here.

## routing_rules (changed)

- new column `match_sender_domain` text, nullable; `match_type` gains `sender_domain`
- Validation: with `sender_domain`, the column is a valid domain and the other match columns are empty.

## Snapshot (changed)

- routing rule view gains `match_sender_domain`
- `onboarding_tests: [{ token, pool, domain }]`, left out when empty
- `needed_format()` returns 6 if either is used

## Step state (computed, not stored)

`{ step: 1..12, key, status: done | warning | missing | unknown, required: bool, detail, action }`
with keys `domain, dkim, dns, verify, dmarc, bounce_domain, group, routing, simulation, test, delivery, activate`.
Required for activation: `domain, dkim, verify, group, routing, simulation, test, delivery`.
