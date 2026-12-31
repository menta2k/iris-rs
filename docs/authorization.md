# Authentication & Authorization

## Authentication

- **Password login** (`POST /api/v1/auth/login`): Argon2id-verified. If MFA is
  enrolled, returns `mfa_required`; complete with `POST /auth/mfa/verify`.
- **Sessions** are signed + stateless (HMAC). The token is a bearer credential;
  the server validates the token and checks its permission claims on each request.
  Existing sessions retain those claims until expiry. Sign in again after a role
  change. The admin interface signs you out when you replace your own roles.
- **Bootstrap**: on an empty DB, the first owner is seeded from
  `IRIS_BOOTSTRAP_ADMIN_EMAIL` / `IRIS_BOOTSTRAP_ADMIN_PASSWORD`.
- **MFA**: TOTP enroll/confirm/disable. Between password and code, a login can do nothing
  but send the code.
- **API keys** (UI: **Access & Security → API Keys**): for scripts and programs. Every
  signed-in user can make up to 20, with a name and an optional expiry, and use them on every
  endpoint in place of a session: `Authorization: Bearer iris_…`. No MFA code is asked for.
  - A key has no permissions of its own. Each request has those that its user has at that
    moment. Disabling the user or revoking the key works with the next request, on all nodes.
  - Iris keeps only a hash of the key. It is shown once.
  - With a key one cannot manage the own keys, password or MFA. Everything else that the user
    may do is possible, so keep the key of an owner like the password.
  - `user:read` lists the keys of others, `user:write` revokes them (**Users → API keys**);
    those of an owner only an owner.
  - The audit log names the key in `via_key` for all that was done with it.
  - A new password does not revoke keys. After an account was in wrong hands, look at its
    keys too, and at users that were made or changed by it.

## Authorization (RBAC)

Fine-grained permissions (e.g. `vmta:write`, `mail:read`, `settings:write`,
`injection:write`) are enforced **server-side** on every gated handler via the
`AuthUser` extractor + `require(Permission)`. Built-in roles: `owner` (wildcard
`*`), `operator`, `security_admin`, `viewer`; custom roles are supported.

Injection (`/api/v1/inject`, `/api/v1/send.json`, `/api/inject`) is not behind a
session: it checks a managed **injection credential** instead. A wrong or disabled one
gets 401; `send.json` answers 200 with `success: 0`, as GreenArrow does. Injection can
have [a port of its own](greenarrow-injection.md#a-port-of-its-own).

## Admin permissions

| Operation | Required grant |
| --- | --- |
| Manage your own API keys | Signed-in session, not an API key |
| Change your own password | Signed-in session and current password |
| List users and roles, view audit entries | `user:read` for users and roles, `audit:read` for audit |
| Reset another password, replace roles or disable a user | `user:write` |
| Manage mailbox or injection credentials | `monitoring:write` or `injection:write`, respectively |
| Read probe content and events | `monitoring:read` |
| Read mail logs, subscribe to live mail or inspect DMARC evidence | `mail:read` |
| Read worker errors or spam results | `worker-logs:read` or `rspamd:read`, respectively |
| Seed blueprints, toggle signing or delete inbound routes | `vmta:write`, `dkim:write` or `webhook:write`, respectively |
| Read or update the system monitor | `settings:read` to read, `settings:write` to save or test channels |
| Delete classifications or processors, test processors | `settings:write` |

Role edits replace the full list. Unknown or repeated roles are rejected.
At least one enabled owner must remain. Only an owner can create, change, disable
or reset the password of an owner, or give someone a role with full access.
A password reset does not end sessions that are open. They last until expiry. Passwords for users require at least
12 Unicode characters. Mailbox and injection credentials require a nonblank
password at creation and rotation. These values are write-only.

Live mail checks the session and grant when each subscription opens. An
existing connection does not recheck claims for each message. Reconnect after
signing in again to use updated permissions.

## Tools → Self Test

`POST /api/v1/tools/self-test` (UI: **Tools → Self Test**) runs a read-only,
system-wide health sweep over the current configuration — DNS (EHLO A/AAAA, egress
PTR + forward-confirmed reverse DNS, MX), DKIM (published `v=DKIM1` key matches the
configured key), SPF (`v=spf1` presence/single-record + egress-IP scan), and TLS
(chain trust, expiry with a near-expiry warning, hostname match) — and returns one
aggregated report (`healthy` / `warnings` / `failures`). It changes nothing and is
gated by the `tools:read` permission (granted to `owner`, `operator`, and `viewer`).

DNS questions go to the resolver of the node, which may answer from its cache for a while
after you change a record. To ask public servers directly, enter them under **Operations
Console → Global Settings → DNS servers for checks**, for example `1.1.1.1, 8.8.8.8`. Self
Test, Domain Health and Add Sending Domain then use these servers on every node, and the
Self Test page names them. Public servers cache too, for the lifetime (TTL) of a record.
Blocklist lookups keep using the node's resolver, because blocklists refuse questions from
public resolvers. Leave the field empty if your host names exist only in an internal DNS:
public servers do not know them.

## Audit

Privileged actions (config apply, service control, …) are recorded to the audit
log (`GET /api/v1/audit`).
