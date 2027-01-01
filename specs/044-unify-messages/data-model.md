# Data model — Unified message search and investigation

A support operator can follow a delivery event to one investigation and return to the original search.

| Field | Constraints and transitions |
| --- | --- |
| `MessageView.mode` | Search groups by message identity. Live lists distinct event IDs. Switching suspends the prior stream and restores compatible criteria only. |
| `Evidence.messageId` | Use the existing investigation identifier when verified. Retain the selected event ID separately and never treat an arbitrary header as the stored identifier. |

## Relationship and lifecycle

Each grouped result may have many events. Keep evidence scoped to its selected event and load the timeline from its verified message ID.

Keep one live subscription per open list. Never push raw SMTP data into history or retain it after logout.
