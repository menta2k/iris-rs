# Data Model: Message timeline

## mail_events (hypertable on `occurred_at`)

| Field | Type | Rule |
|---|---|---|
| occurred_at | timestamptz | required; from the record |
| event_key | text | required; 32 hex digits; unique with `occurred_at` |
| kumo_id | text | required |
| type | text | required; one of the types that are not final (research D4) |
| sender, recipient, domain | text | optional |
| egress_source, peer, response, queue, node | text | optional |
| attempt | integer | required, >= 0 |
| size_bytes | bigint | optional |

Indexes: unique (`event_key`, `occurred_at`); (`kumo_id`, `occurred_at`); (`lower(recipient)`, `occurred_at` desc); (`lower(sender)`, `occurred_at` desc).

## Changes

- `mail_records`: `attempt integer`, `peer text`, `queue text`, `node text`, all optional; index on (`lower(recipient)`, `occurred_at` desc) and (`lower(sender)`, `occurred_at` desc).
- `dsn_messages.message_id text`, `feedback_reports.message_id text`: optional; set only after the signature was verified; indexed.
- `global_settings.record_message_events boolean`: required, default false.
- `retention_policies`: row for `mail_events`, compress after 2 days, drop after 30.

## Timeline entry (response)

`at`, `kind` (`reception`, `attempt`, `result`, `bounce_message`, `complaint`, `other`), `type`, `attempt`, `response`, `egress_source`, `peer`, `node`.
