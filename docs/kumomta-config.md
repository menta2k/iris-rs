# KumoMTA Policy Generation

iris-rs compiles the operator's configuration into a KumoMTA Lua policy
deterministically (constitution Principle V).

## Pipeline

1. **Assemble** a typed `ConfigSnapshot` from the repositories (listeners,
   VMTAs, groups, routing rules, DKIM signers, TLS policies, inbound routes).
2. **Sort** every collection by a stable key — identical desired state yields
   byte-identical output.
3. **Render** via minijinja (`templates/policy.lua.jinja`) with whitespace
   control and a normalized trailing newline.
4. **Lint** by parsing the output with `full_moon`. A policy that does not parse
   as valid Lua is never applied.
5. **Checksum** twice with SHA-256: the full content, and just the
   `kumo.on('init')` block.

## Preview / apply

- `GET /api/v1/kumo-config/preview` → `content`, `checksum`, `init_checksum`,
  `lint_issues`, `valid`.
- `POST /api/v1/kumo-config/apply` → writes via the `MtaAdapter` and reloads or
  restarts: a changed **init-block** checksum requires a restart; any other
  change is a reload. The apply is audited.
- `GET /api/v1/kumo-config/status` reports drift + whether a restart is pending.

## Reload vs restart

The init block holds listeners + process-level setup that kumod only re-reads on
restart. Everything else (queues, egress, DKIM signing, TLS policy) is
reload-safe. The dual checksum distinguishes the two automatically.
