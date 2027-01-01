# Research — VMTA and sending IP management

Baseline reviewed at `5fb871f`. Use 043 navigation, 016 warm-up and 028 shared limits.

## Decision and alternatives

SendingIp already shows history and Warmup owns schedule actions. Reuse sendingIps.ts and share the controls. Avoid merging VMTA records by IP because warm-ups reference VMTA IDs.

## Evidence and risk

Start with `frontend/src/services/sendingIps.ts` as the planned boundary. Check existing behavior in `crates/iris-api/tests/contract/warmup.rs`. Set up two VMTA IDs on the same address, a disabled source, a legacy unassigned schedule, a default route and two group memberships. Keep a second session for concurrent edits.

## Validation decision

Invalidate both views after a write. Recheck entity and schedule ownership on submit to avoid stale edits. A removed source, null assignment or changed schedule blocks stale actions. A VMTA name or shared IP alone cannot authorize an edit.

Use [the interface contract](contracts/interface.md) for missing data and permission cases. The negative control is the same fixture without the new action. Compare state before and after the operation.
