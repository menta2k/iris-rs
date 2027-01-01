# Data model — Bounce classification and suppression decisions

A deliverability operator can explain a refusal and inspect the address decision without repeating a test.

| Field | Constraints and transitions |
| --- | --- |
| `Reply.decision` | One of suppress, count or none with policy, watch or as_before provenance. Missing evidence is unknown. |
| `Preview.sample` | At most 100 authorized responses from the selected interval, newest first with stable ID tie-break. Exclude message bodies and report the sampled denominator. |

## Relationship and lifecycle

A test resolves a classification under one policy revision. Preview aggregates compare the same records under the original and proposed policies.

Bound previews to 100 records. A preview uses the same classifier with an in-memory draft. No per-recipient suppression mutation or persisted draft.
