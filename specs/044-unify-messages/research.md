# Research — Unified message search and investigation

Baseline reviewed at `5fb871f`. Use 043 navigation and existing 041 investigations.

## Decision and alternatives

Messages.vue and MailLogs.vue both embed MessageTimeline. Reuse 041 investigation and the original event record. Reconstructing the history from a page of events loses attempts.

## Evidence and risk

Start with `frontend/src/services/investigation.ts` as the planned boundary. Check existing behavior in `crates/iris-api/tests/contract/investigation.rs`. Seed one recipient with two deferrals followed by delivery, a second message without facts and a retained configuration. Use the existing stream mock for two new events.

## Validation decision

Keep one live subscription per open list. Never push raw SMTP data into history or retain it after logout. An event without a usable message identifier still opens raw details. A missing historical fact stays unknown. Changing tabs during a late response must never replace a newer selection.

Use [the interface contract](contracts/interface.md) for missing data and permission cases. The negative control is the same fixture without the new action. Compare state before and after the operation.
