# Research — Effective sending limits

Baseline reviewed at `5fb871f`. Integrate with 047 source details and 028 shared limits.

## Decision and alternatives

iris-workers warmup::limit_parts checks adopted snapshots including maintenance. Reuse this calculation and iris-core node_limit. Counting deliveries would miss other attempts and cannot reconstruct token availability.

## Evidence and risk

Start with `crates/iris-core/src/effective_limits.rs` as the planned boundary. Check existing behavior in `crates/iris-api/tests/contract/warmup.rs`. Use two nodes including one in maintenance, one running schedule, staggered adoption and a local connection cap. Simulate missing counters and Valkey loss through fixtures only.

## Validation decision

Use one timestamped snapshot per request. Batch adoption reads where available and avoid one remote request per table row. A stale reading must never imply unlimited capacity. An inactive source, no schedule and exhausted allowance are distinct. Inspection cannot restart a node or consume quota.

Use [the interface contract](contracts/interface.md) for missing data and permission cases. The negative control is the same fixture without the new action. Compare state before and after the operation.
