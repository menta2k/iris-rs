# Interface contract — Unified message search and investigation

## Entry and authorization

Keep /operations/messages and /operations/mail-logs. Use investigationPath for /operations/messages/:id and preserve the originating list in history state. Pass ?version=N to /operations/config-history. Pass names only as explicit filters when no durable rule ID exists. Keep event JSON out of URLs.

## Observable behavior

- **Find messages or watch events** — Carry recipient and compatible time boundaries between tabs. Retain view-specific filters separately and show any unsupported filter. Keep at most one live subscription.
- **Investigate from either list** — Link the recorded rule, VMTA, source, queue, suppression and retained configuration version with permission checks. Return to the original results, including the selected row.

## Failure and recovery

An event without a usable message identifier still opens raw details. A missing historical fact stays unknown. Changing tabs during a late response must never replace a newer selection.

Keep one live subscription per open list. Never push raw SMTP data into history or retain it after logout.

Keep current server authorization and documented error codes. Avoid secret values in URLs, responses, diagnostics and audit. Preserve independent access to existing operations. Preserve existing HTTP contracts and route parameters.
