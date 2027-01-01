# Interface contract — VMTA and sending IP management

## Entry and authorization

Preserve /outbound/vmtas, /outbound/groups, /outbound/sending-ips/:id and /outbound/warmup. Use vmta_id and schedule ID for selection, verify ownership on refresh. Keep existing write checks and collect authorized dependencies from the applicable rule, default route and group lists.

## Observable behavior

- **Identify the correct source** — Preserve disabled sources, multiple identities sharing an IP and legacy schedules without a VMTA. Show known rule and group dependencies before disabling, with an explicit incomplete indicator if any are hidden.
- **Manage one schedule** — Explain applied, waiting for configuration, disabled, shaping-controlled and paused states. Refresh both list and detail after a change and keep the original selection.

## Failure and recovery

A removed source, null assignment or changed schedule blocks stale actions. A VMTA name or shared IP alone cannot authorize an edit.

Invalidate both views after a write. Recheck entity and schedule ownership on submit to avoid stale edits.

Keep current server authorization and documented error codes. Avoid secret values in URLs, responses, diagnostics and audit. Preserve independent access to existing operations. Preserve existing HTTP contracts and route parameters.

## Schedule revision

Warm-up responses include `updated_at`. An editor supplies this value as `expected_updated_at` on update, start, pause, resume or delete. For an assigned schedule it also supplies the returned `vmta_id` as `expected_vmta_id`. Omit the VMTA parameter when repairing or removing an unassigned legacy schedule. The server rejects a changed revision or assignment with HTTP 409, including changes between request validation and storage. Existing clients can omit both parameters.
