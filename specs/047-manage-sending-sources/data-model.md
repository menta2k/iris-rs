# Data model — VMTA and sending IP management

An operator can inspect a sending identity and manage its warm-up without looking up the address again.

| Field | Constraints and transitions |
| --- | --- |
| `Source.vmtaId` | Stable identity for navigation and edits. Unassigned legacy rows remain visible but have no inferred source. |
| `Schedule.state` | Draft, active, paused or completed keyed by schedule ID. Treat applied and waits_for as independent facts. |

## Relationship and lifecycle

One VMTA can belong to several groups. A schedule references its VMTA or remains unassigned. Refresh after each existing transition.

Invalidate both views after a write. Recheck entity and schedule ownership on submit to avoid stale edits.
