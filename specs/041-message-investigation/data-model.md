# Data Model: Advanced Message Investigation

## mail_records and mail_events (existing tables, the same new nullable columns)

| Field | Type | Meaning | Rules |
|---|---|---|---|
| `mail_records.submitted_via` | text | listener as `address:port`, or `inject` | at most 64 chars |
| `mail_records.submitted_by` | text | SMTP username or name of the injection credential | at most 255 chars; never a secret |
| `mail_records.client_address` | text | address of the submitting client | an IP address |
| `mail_records.submitted_at` | timestamptz | when KumoMTA received the message | not after `occurred_at` |
| `mail_records.vmta_group` | text | group chosen by routing (the tenant) | at most 255 chars |
| `mail_records.source_address` | text | IP the last attempt left from | an IP address |
| `mail_records.dkim_identity` | text | `domain/selector` it was signed with; empty string: not signed; null: not recorded | at most 320 chars |
| `mail_records.config_version` | bigint | configuration version in force on its node | no foreign key: numbers outlive pruned versions |
| `mail_records.response_code` | smallint | SMTP code of the last answer | 200 to 599 |

Every stored record carries what its log record says (see research.md, Outcome). One more column: `return_address` (text), the signed return address when the sender shown is the original one. Existing columns reused: `egress_source` (VMTA), `node`, `provider`, `routing_rule`, `attempt`, `sender` (return address), `kumo_id` (submission ID).

## node_config_versions

Not built: see research.md R3, Outcome.

## global_settings (existing)

| Field | Type | Rules |
|---|---|---|
| `global_settings.record_message_facts` | boolean | default false; takes effect after Apply config |

## Investigation (computed, not stored)

Built per request from one `mail_records` row, its events if any, the current configuration (only to say whether a recorded name still exists) and `config_versions` (only to say whether the version is still kept).
