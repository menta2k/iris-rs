# Data model — Effective delivery policy lookup

An operator can explain how a destination would be handled before sending a message or applying a change.

| Field | Constraints and transitions |
| --- | --- |
| `Lookup.context` | One validated simulated envelope and target node per comparison. Incomplete inputs cannot imply a definitive match. Keep headers session-local. |
| `Comparison.target` | Active, pending or retained numeric version. Bind to a revision and node, label current-only runtime facts and suppress inaccessible details. |

## Relationship and lifecycle

Compare two results for one immutable lookup context. Input edits invalidate both results and cancel stale work.

Bound work to two isolated evaluations per comparison, each using existing simulator limits. New evidence must never alter rendering.
