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

## Allowed From domains (submission guardrail, spec 007)

A submission listener MAY carry an optional `allowed_from_domains` list. When it is
non-empty, the rendered policy adds a guard in `smtp_server_message_received`: an
**authenticated** session whose header `From:` domain (case-insensitive, exact — no
implicit subdomains) is not on the list is rejected with `550 5.7.1 sender domain not
permitted`. This is a typo/anti-spoofing guardrail — e.g. a sender authorized for
`example.com` who writes `From: no-reply@example.org` is refused so they fix it.

- Scope: submission listeners only, authenticated sessions only. Inbound-MX
  listeners, unauthenticated/trusted-relay traffic, and the null envelope sender
  (`<>` — bounces/DSNs) are never affected. A missing/unparseable `From:` on an
  opted-in authenticated submission fails closed (rejected).
- The guard is keyed on kumod's `received_via` (the listener's `bind:port`), so each
  submission listener enforces its own list.
- Byte-identical default: when no listener configures a list, **no guard Lua is
  emitted** and the policy renders exactly as before.
- Managed via the listener config (API `allowed_from_domains`, validated as
  well-formed domains at the boundary; UI field shown only for submission
  listeners). Reuses the existing listener read/write permissions.
