# Research: API keys

- **Hash**: SHA-256 without salt. A key is 256 random bits, so guessing is hopeless and a slow password hash would only cost time per request. The hash can be looked up by an index.
- **Form**: `iris_` + 43 characters (base64url). The prefix tells it from a session and lets secret scanners find it.
- **Header**: `Authorization: Bearer`, as for sessions. One way only.
- **Permissions**: read with the key in one query for every request. A cache would delay revocation (FR-004). Alternative: copy permissions into the key; rejected, they would become stale.
- **Last use**: written at most once per minute and key, so that reading does not become writing.
- **Audit**: a wrapper around the audit repository adds the key of the current request. Alternative: pass it through about 60 calls; one would be forgotten.
- **MFA**: the token between password and code was accepted wherever only a login is needed, also for enrolling MFA anew. This made the second factor avoidable, and would have let one make keys. It is refused in `AuthUser`.
