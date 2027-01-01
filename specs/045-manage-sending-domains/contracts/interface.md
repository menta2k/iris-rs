# Interface contract — Sending domain management

## Entry and authorization

Keep /domain-safety/health, /domain-safety/onboarding/:domain, /domain-safety/dkim, /domain-safety/domain-check and /operations/dmarc. Use an optional domain query for scoped lists. Fetch all relevant pages or add an authorized paginated projection if a complete join cannot be obtained. Do not equate receiver domain with sending domain.

## Observable behavior

- **Find and resume a domain** — Make Add domain start or resume the existing twelve-step wizard. Preserve manual DKIM creation, all setup checks, abandon and explicit activation.
- **Maintain a selected domain** — Retain manual DNS checks for arbitrary domains without registration. Distinguish a live check from periodic evidence, enforce separate report and routing permissions, and direct global return address edits to global settings.

## Failure and recovery

Report data may be unavailable to a DKIM operator. A reports-only user retains the all-domain report list. Partial loading must show an unavailable source instead of suggesting a missing key.

Keep section failures local. Test a domain beyond the first inventory page and do not request unauthorized sources.

Keep current server authorization and documented error codes. Avoid secret values in URLs, responses, diagnostics and audit. Preserve independent access to existing operations. Preserve existing HTTP contracts and route parameters.


## DMARC report scope

`GET /api/v1/dmarc/reports?domain=example.test` accepts an optional normalized domain. The filter compares the full domain ignoring case and a trailing dot before text search and pagination. Report permission stays `mail:read`. Without the filter the existing all-domain result and response shape are preserved. An invalid domain returns 400.
