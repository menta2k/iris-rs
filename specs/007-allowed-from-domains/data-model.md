# Data Model: Allowed From Domains (Submission Guardrail)

One existing entity gains one new field. No new tables or entities.

## Entity: Listener (existing — extended)

Represents a configured SMTP listener. Defined in `crates/iris-core/src/entity.rs`
(`struct Listener`) and stored in the `listeners` table.

### New field

- **Listener.allowed_from_domains**: `Vec<String>` — the set of authorized `From:` header domains
  for authenticated submissions on this listener.
  - **Type/representation**: list of lowercase domain strings. Stored as Postgres
    `text[] NOT NULL DEFAULT '{}'`. Serialized in the config snapshot `listeners` jsonb as a JSON
    array of strings.
  - **Default / backward compatibility**: empty (`[]` / `'{}'`). Empty ⇒ no restriction ⇒ the
    rendered kumod policy is byte-identical to the pre-feature output (FR-005, SC-003).
  - **Applicability**: meaningful only when `Listener.kind == "submission"`. A non-empty value on a
    `kind == "inbound-mx"` listener is a configuration error, rejected at the API boundary (FR-001,
    R7), mirroring the existing inbound-mx relay-allowlist guard.
  - **Entry constraints (validated at the API boundary, FR-009)**: each entry MUST be a
    syntactically well-formed domain — non-empty after trim, length ≤ 253, no whitespace, no `@`,
    valid domain label/charset; stored lower-cased. Malformed entry ⇒ whole request rejected.
  - **Normalization / determinism (FR-006, FR-011, R6)**: entries are lower-cased, de-duplicated,
    and sorted in `ConfigSnapshot::sorted()` so identical logical config renders identical bytes.
  - **Secret classification**: NOT secret. Domains may appear in rendered policy, snapshots, audit,
    and API responses (constitution VIII is not engaged).

### Existing fields (unchanged, for reference)

`id`, `name`, `kind` (`"submission"` | `"inbound-mx"`), `bind`, `port`, `hostname`,
`relay_allowlist: Vec<String>`, `tls_enabled`, `tls_cert_path`, `tls_key_path`, `require_auth`,
`max_message_size`, `enabled`.

## Derived rendering view (not persisted)

- **Guarded listener**: a `Listener` with `kind == "submission"` and a non-empty
  `allowed_from_domains`. The renderer derives, from `ConfigSnapshot.listeners`, the sorted list of
  guarded listeners and a boolean "any guarded listener exists". Both drive the gated emission of the
  `IRIS_ALLOWED_FROM` Lua table and the guard block (R5). Keyed by `bind:port` (R1).

## Relationships

- `allowed_from_domains` belongs to exactly one `Listener`. No cross-entity relationship, no foreign
  keys. (A later enhancement may cross-check these domains against DKIM/SPF config for the Self Test,
  but that is explicitly out of scope here.)

## Storage & migration

- **Migration** `crates/iris-db/migrations/0015_listener_allowed_from.sql` (forward-only, additive):
  `ALTER TABLE listeners ADD COLUMN IF NOT EXISTS allowed_from_domains text[] NOT NULL DEFAULT '{}';`
  Mirrors `0014_listener_parity.sql`; leaves existing rows and prior migration checksums untouched.
- **Repo** `crates/iris-db/src/repo/outbound.rs`: add the column to the `listeners` row mapping
  (`r.get("allowed_from_domains")`), the `NewListener` struct, and the INSERT/UPDATE statements —
  mirroring `relay_allowlist`.

## State transitions

None. The field is static configuration; it takes effect on the next config apply/reload like any
other listener attribute (SC-004).
