# Authentication & Authorization

## Authentication

- **Password login** (`POST /api/v1/auth/login`): Argon2id-verified. If MFA is
  enrolled, returns `mfa_required`; complete with `POST /auth/mfa/verify`.
- **Sessions** are signed + stateless (HMAC). The token is a bearer credential;
  the server validates the signature and loads the user's permissions per request.
- **Bootstrap**: on an empty DB, the first owner is seeded from
  `IRIS_BOOTSTRAP_ADMIN_EMAIL` / `IRIS_BOOTSTRAP_ADMIN_PASSWORD`.
- **MFA**: TOTP enroll/confirm/disable.

## Authorization (RBAC)

Fine-grained permissions (e.g. `vmta:write`, `mail:read`, `settings:write`,
`injection:write`) are enforced **server-side** on every gated handler via the
`AuthUser` extractor + `require(Permission)`. Built-in roles: `owner` (wildcard
`*`), `operator`, `security_admin`, `viewer`; custom roles are supported.

The injection listener (`POST /api/v1/inject`) is the one endpoint not behind a
session: it authenticates a managed **injection credential** (GreenArrow-compatible)
instead, rejecting invalid/disabled credentials with 401.

## Audit

Privileged actions (config apply, service control, …) are recorded to the audit
log (`GET /api/v1/audit`).
