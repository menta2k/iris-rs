# Interface contract — Bounce classification and suppression decisions

## Entry and authorization

Keep /bounce-rules/test and existing list URLs. For the proposed POST /api/v1/bounce-rules/preview require suppression:write and mail:read, validate one draft and interval, return aggregate differences and redacted reason codes. Reject invalid drafts with 400 and unauthorized requests with 403. Never write recipient state.

## Observable behavior

- **Explain a refusal once** — Explain the matching custom or built-in rule, cause, threshold, duration, count or action and reason. Distinguish watch, current cause policy and legacy fallback. A test must leave stored evidence and counters unchanged.
- **Review a recipient decision** — Preserve rule order, cause editing, lookup, import, export and confirmed removal. Show an unsaved rule preview against a bounded sample of recorded responses with changed and unchanged counts. Apply nothing until saved.

## Failure and recovery

An absent threshold, incomplete address history or unavailable cause is shown explicitly. Sender or infrastructure faults must retain existing recipient protection. Test input stays out of URLs and logs.

Bound previews to 100 records. A preview uses the same classifier with an in-memory draft. No per-recipient suppression mutation or persisted draft.

Keep current server authorization and documented error codes. Avoid secret values in URLs, responses, diagnostics and audit. Preserve independent access to existing operations. Document all new fields in the generated OpenAPI contract and matching typed consumers before exposing them.
