# Research: Allowed From Domains (Submission Guardrail)

Phase 0 decisions. All technical unknowns are resolved; each decision cites the proven pattern in
the existing codebase or the kumod reference it relies on.

## R1 — Which listener's allow-list applies, inside one global `smtp_server_message_received`

**Decision**: Render a per-listener lookup table keyed by the listener's `bind:port` string and match
it against `msg:get_meta('received_via')`. kumod defines `received_via` as the **IP:port of the
listener handling the session**, and copies connection metadata into message metadata before
`smtp_server_message_received` fires, so `msg:get_meta('received_via')` is available there (the
template already reads connection-plane metadata this way — `msg:get_meta('received_from')` at
policy.lua.jinja:460).

```lua
local IRIS_ALLOWED_FROM = {
  ['0.0.0.0:587'] = { ['example.com'] = true, ['example.net'] = true },
}
```

**Rationale**: `received_via` is the only connection key that identifies the accepting listener, and
it equals the listener's configured `listen = 'bind:port'`. No per-connection meta needs to be set
by us; we reuse what kumod already provides.

**Verification / fallback**: For a wildcard bind (`0.0.0.0`), confirm against **real kumod** (the
`tests/e2e-behavior` harness) whether `received_via` reports the configured `0.0.0.0:port` or a
resolved interface IP. If it reports a resolved IP, fall back to keying the table by the **port**
component of `received_via` (`received_via:match(':(%d+)$')`), documented as: submission listeners
that enable the guardrail use distinct ports (true for 587/465 in practice). The behavioral e2e
scenario is the acceptance proof either way.

**Alternatives rejected**: (a) keying by listener `hostname` — hostnames are not guaranteed unique
and need not match the connection; (b) a dedicated `smtp_server_mail_from`/`connection_accepted`
hook to stamp a listener id — more moving parts and an extra registered handler for no gain, since
`received_via` already carries the listener identity.

## R2 — Extracting and comparing the header `From:` domain

**Decision**: Use `msg:from_header()` and read `.domain`, lower-cased — the exact pattern VERP
already uses at policy.lua.jinja:262 (`local fdom = fh and fh.domain and string.lower(fh.domain)`).
Compare against the rendered allow-set with a case-insensitive key (the set is rendered already
lower-cased, and the lookup lower-cases the observed domain).

**Rationale**: Proven, in-tree API; `.domain` is the author domain of the `From:` header — the
identity a sender typos and the one the spec targets. Case-insensitivity (FR-006) is a one-call
`string.lower`.

**Multi-address / whitespace**: `msg:from_header().domain` surfaces the parsed primary author
domain; display names are already stripped by the parser. If kumod exposes multiple addresses on
the header, the implementation checks every surfaced domain (FR edge: "every author domain must be
allowed"); if only the primary is exposed, v1 validates the primary and this is recorded as a known
limitation in quickstart. Subdomain matching is exact (no implicit parent match) — the lookup is a
direct table hit, so `mail.example.com` does not match a listed `example.com` (FR-006).

## R3 — Gating on "authenticated session on a submission listener"

**Decision**: Treat a message as authenticated iff `msg:get_meta('authz_id')` or
`msg:get_meta('authn_id')` is set — the identical check the template uses for relay authorization
(policy.lua.jinja:131,280), read from msg meta (conn meta is copied to msg meta per R1).

**Rationale**: SMTP AUTH identity is only ever present on auth-enabled submission listeners, so this
single check simultaneously enforces "submission + authenticated" without iris needing to teach
kumod its listener taxonomy. Unauthenticated/trusted-relay peers have no `authn_id`/`authz_id` and
are therefore never gated (FR-004). As defense in depth, the lookup table is only populated for
listeners whose iris `kind == "submission"`, so an entry can never key an inbound-MX listener.

## R4 — Never breaking bounces / null sender

**Decision**: Guard only runs when the message is an authenticated submission (R3). Bounces and
delivery-status notifications arrive unauthenticated on inbound-MX listeners (envelope `<>`), so
they are already excluded. Additionally, if `msg:sender()` has an empty domain (null sender), the
guard returns early without rejecting — belt-and-suspenders for FR-004/SC-006.

**Rationale**: The auth gate already excludes bounce traffic; the explicit null-sender short-circuit
guarantees the carve-out even if a future config authenticates such a path.

## R5 — Byte-identical default render (the hard gate)

**Decision**: Emit the `IRIS_ALLOWED_FROM` table **and** the guard block only when
`listeners | selectattr('kind','equalto','submission') | selectattr('allowed_from_domains') | ...`
yields at least one listener with a non-empty set. When none do, the template produces exactly the
bytes it produces today (FR-005/SC-003).

**Rationale**: Constitution V and the project's standing byte-identical-default rule. Implemented as
a jinja `{%- if ... %}` wrapper computed from the already-available `listeners` context; the golden
test asserts the empty-set snapshot renders identically to the pre-feature golden.

**Mechanics**: Precompute in the renderer (or inline in the template) a boolean "any guarded
listener" and a filtered, sorted list of guarded listeners, so the template has no logic beyond
iteration. Prefer a small renderer-side view value over heavy jinja filtering, per constitution VI.

## R6 — Determinism

**Decision**: Sort each listener's `allowed_from_domains` (and dedupe, lower-cased) in
`ConfigSnapshot::sorted()` alongside the existing listener sorting, so identical logical config
always renders identical bytes (constitution V; mirrors how `relay_allowlist` and other list fields
are already normalized).

**Rationale**: The render reads `snap.listeners` directly (render.rs:72); sorting at snapshot time is
the established determinism point and is covered by the existing determinism test
(`tests/determinism.rs`) once the new field is included.

## R7 — Domain validation at the API boundary

**Decision**: Validate each `allowed_from_domains` entry in `ListenerBody::validate()`
(outbound.rs) as a syntactically well-formed domain: non-empty, ≤253 chars, label/charset rules,
no `@`, no whitespace, lower-cased on store. Reject the whole request with a boundary error
(constitution IV) if any entry is malformed. The field is only meaningful for `kind ==
"submission"`; a non-empty list on an inbound-MX listener is rejected as a config error (mirrors the
existing inbound-mx relay-allowlist guard in outbound.rs:112).

**Rationale**: Fail fast at the boundary; never store a malformed entry that could weaken or distort
the guard (FR-009). Reuses the existing `ListenerBody::validate()` pattern and error type.

## R8 — Storage shape

**Decision**: Add `allowed_from_domains text[] NOT NULL DEFAULT '{}'` to `listeners` via a new
forward-only additive migration (`0015_listener_allowed_from.sql`), mirroring how `relay_allowlist`
is stored and read (`r.get("relay_allowlist") -> Vec<String>`, repo/outbound.rs:39). The config
snapshot's `listeners` jsonb carries the field automatically once the entity has it.

**Rationale**: A Postgres text array is exactly how the sibling `relay_allowlist` is modeled; the
default `'{}'` preserves every existing row unchanged (byte-identical default).

## Sources

- [KumoMTA — Connection Metadata Object](https://docs.kumomta.com/reference/connectionmeta/)
- [KumoMTA — Predefined Metadata](https://docs.kumomta.com/reference/metadata/)
- [KumoMTA — smtp_server_message_received](https://docs.kumomta.com/reference/events/smtp_server_message_received/)
- In-tree proven patterns: `crates/iris-policy/src/templates/policy.lua.jinja` (from_header:262,
  authz/authn:131,280, received_from:460); `crates/iris-db/src/repo/outbound.rs:39`;
  `crates/iris-api/src/handlers/outbound.rs:112`.
