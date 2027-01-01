# Interface contract — Effective delivery policy lookup

## Entry and authorization

Reuse POST /api/v1/simulator/run with routing:read, existing historical vmta:read checks and suppression and webhook redaction. Include revision, candidates, origin and unknowns. Keep limits from 048 separately labeled when available. Resolve both sides with identical inputs and cancel obsolete comparisons.

## Observable behavior

- **Explain one destination** — When a decision depends on missing data, request that context or show uncertainty. Distinguish a possible source from a guaranteed one. A source filter must never force an impossible route.
- **Compare policy revisions** — Show changed decisions, rule and version links, unsupported behavior and provenance. Respect permissions for history, suppression and inbound details and retain saved test functionality.

## Failure and recovery

A stored blueprint name alone cannot establish that it was applied. A deleted version or unobserved automation rate stays unavailable. Do not mix simulated and historical facts.

Bound work to two isolated evaluations per comparison, each using existing simulator limits. New evidence must never alter rendering.

Keep current server authorization and documented error codes. Avoid secret values in URLs, responses, diagnostics and audit. Preserve independent access to existing operations. Document all new fields in the generated OpenAPI contract and matching typed consumers before exposing them.

## Inspection request

Set `inspect: true` to receive per-side evidence and current observations. Supply up to two targets. An optional `source_id` checks the same VMTA identity against both evaluated sides and requires VMTA read access. A named node in inspection mode requires cluster read access. A history target still requires VMTA read access. The existing request shape and three-target limit remain supported when inspection is omitted.

`evidence` describes the snapshot used to simulate that side. `observations.suppressed_now` describes current suppression only and is null when it cannot be disclosed. The historical or pending simulation uses snapshot policy rather than current warm-up counters. The browser keeps header inputs in the form and excludes them from links.
