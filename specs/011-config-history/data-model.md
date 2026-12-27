# Data Model: Configuration history

Migration `0026_config_history.sql`. Additive.

## ConfigVersion (`config_versions`, new)

| Field | Type | Rule |
|---|---|---|
| `version` | bigint | identity, primary key; shown as `v128` |
| `created_at` | timestamptz | default now() |
| `author` | text | required |
| `note` | text | nullable, at most 500 characters |
| `revision` | text | required |
| `init_checksum` | text | required |
| `snapshot` | jsonb | required |
| `content` | text | required; shared rendered policy |
| `policy_format` | integer | >= 1 |
| `epoch` | bigint | >= 0 |
| `restored_from` | bigint | nullable; the number is kept even after that version is pruned |
| `summary` | jsonb | counts of added, changed and removed entries by type |

Rows are never updated. Pruning keeps the newest 200 and the active one. Gaps in numbering are possible after a failed transaction.

Migration: if `config_state.snapshot` is not empty, it becomes the first version with the note "Active at upgrade". Standalone installations have no stored snapshot, so their history starts at the next apply.

## ConfigState (`config_state`, existing)

| Field | Type | Rule |
|---|---|---|
| `version` | bigint | new; nullable; the active version |

## ConfigRestorePending (`config_restore_pending`, new)

| Field | Type | Rule |
|---|---|---|
| `id` | integer | primary key, always 1 |
| `from_version` | bigint | required |
| `revision` | text | required; revision right after the restore |
| `restored_by` | text | required |

Deleted by the next apply, whether or not it matched.

## Difference (computed)

`entity` (`listener`, `vmta`, `vmta_group`, `routing_rule`, `dkim`, `tls_policy`, `inbound_route`, `smtp_auth_user`, `global`), `name`, `change` (`added`, `removed`, `changed`), `fields: [{ field, old, new }]`, `restorable`. Sorted by entity, then name.

## RestorePlan (computed)

`from_version`, `base_revision`, `changes: Difference[]`, `disabled: []`, `removed: []`, `obstacles: [{ code, message }]`, `not_restorable: Difference[]`.
