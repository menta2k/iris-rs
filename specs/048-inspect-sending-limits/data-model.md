# Data model — Effective sending limits

An operator can tell which restrictions apply to a sending source and why a cluster appears slower than configured.

| Field | Constraints and transitions |
| --- | --- |
| `Limit.measure` | Value with unit, window, scope, origin and evidence time or explicit unknown reason. Compare only equal dimensions with known semantics. |
| `Allocation.parts` | Positive division factor from the existing warm-up calculation. Report sharing only when effective on every participating node. Missing evidence cannot imply convergence. |

## Relationship and lifecycle

A source may have multiple limits. Each limit references its effective node scope and observed allocation for one instant.

Use one timestamped snapshot per request. Batch adoption reads where available and avoid one remote request per table row.
