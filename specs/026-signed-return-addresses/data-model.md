# Data model: Signed return addresses

`global_settings`

| Field | Type | Rule |
|---|---|---|
| `GlobalSettings.signed_return_addresses` | boolean | default false; needs a bounce domain |
| `GlobalSettings.bounce_domain` | text | empty, a domain, or a pattern in which `{domain}` appears once as whole labels, with more labels around it |

`return_address_secret`: one row

| Field | Type | Rule |
|---|---|---|
| `ReturnAddressSecret.id` | smallint | always 1 |
| `ReturnAddressSecret.secret_enc` | text | AES-GCM; 64 hex characters inside |
| `ReturnAddressSecret.created_at` | timestamptz | |

Snapshot: `global.verp.key_path` (left out when empty) names the file `iris-return-address.key`.
