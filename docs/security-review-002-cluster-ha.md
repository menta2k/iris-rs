# Security review — spec 002 cluster-HA (T051)

Read-only security review of the cluster-HA feature's security-sensitive code
(inter-node RPC auth, config-apply fencing, the injection-auth cache, cluster
RBAC, and cluster config handling). **No CRITICAL findings.** 2 HIGH, 3 MEDIUM,
3 LOW; most are now fixed, the rest are tracked below with rationale.

## Verified already-correct (no change needed)

- Inter-node HMAC uses a **constant-time** comparison (`verify_slice`).
- All three Raft RPC handlers **verify the MAC before deserializing** the body.
- `Signer`, `NetworkClient`, `NetworkFactory`, `RaftRpcServer`, `PgEpochStore`
  and the caching repo have **redacted `Debug`** impls; the secret never goes on
  the wire (only the tag), and no log statement contains it.
- `Signer::new` rejects an empty/whitespace secret; config validation requires a
  secret when clustering is enabled; `IRIS_CLUSTER_SECRET` env override works.
- **RBAC**: `/cluster/status`, `/cluster/buffer` and `/metrics` each call
  `require(Permission::ClusterRead)` first. `/metrics` exposes only numeric
  gauges (no PII/secrets); `/cluster/status` only node id/role/term.
- The injection-auth cache stores **AES-GCM ciphertext only** (`password_enc`);
  no plaintext, nothing logs it; keys are namespaced (`u:` vs UUID `i:`).
- Epoch CAS is a single atomic `UPDATE ... WHERE epoch <= $1` with
  `rows_affected` checked; the SQL is parameterized (no injection).

## Fixed in this change

| # | Sev | Finding | Fix |
|---|-----|---------|-----|
| MEDIUM-1 | HIGH-adjacent | `cluster.secret` only checked non-empty — a 1-char secret was weak HMAC key material | Require ≥32 chars when `cluster.enabled` (`iris-config`), unless `dev_bypass` |
| MEDIUM-2 | — | `ClusterConfig` derived `Debug` with a plaintext `secret` — a future `debug!(?cfg)` would leak it | Manual redacted `Debug` for `ClusterConfig` |
| MEDIUM-3 | — | Injection-auth cache had no TTL; a revoked/disabled credential whose invalidation was missed could authenticate forever; mutation errors were swallowed | 7-day TTL (survives realistic outages, caps staleness), refreshed on each cold read; `set_password`/`set_enabled`/`delete` now **invalidate** (fail-safe to Postgres) instead of mutating in place; failed cache writes are `warn`-logged |
| HIGH-2 | HIGH | Raft RPC router had an implicit body limit and buffered the body before auth | Explicit, bounded `DefaultBodyLimit` (16 MiB) on the RPC router; `cluster.bind` now required when clustering is enabled |
| HIGH-1 | HIGH | HMAC covered only the body, so a captured request could be replayed indefinitely, redirected to another endpoint, or replayed against another node | The tag now binds `path \| target_node_id \| ts \| nonce \| body`; the server rejects a timestamp skewed >30s and remembers nonces within the window (a `ReplayGuard`), authenticating **before** touching the replay cache. Closes the temporal-, cross-endpoint- and cross-node-replay windows. |
| LOW-1 | LOW | Epoch `i64::try_from(..).unwrap_or(i64::MAX)` would fence forever on overflow; `current()` hid a negative | Both now return an error on conversion failure |

## Tracked residuals (documented, not fixed here)

- **HIGH-1 sub-item — transport confidentiality.** The MAC gives authentication
  + integrity + replay protection, but peer URLs are not required to be `https`,
  so the RPC payloads are not encrypted in transit. **Deliberately deferred:**
  `base_url` defaults to `http` and the e2e cluster harness uses http between
  nodes, so enforcing https would change default behavior and break that harness;
  the interface is private and already authenticated. **Follow-up:** a
  `cluster.allow_insecure` knob (default off) that otherwise requires `https`
  peer URLs. Behind the off-by-default `raft` feature on a private interface.
- **LOW-2 — fencing residual window (architectural).** The gate is a CAS
  followed by a separate `policy.apply`; a leader deposed in that window can
  apply once at its term. Inherent to this design; the window closes when the
  new leader performs its own CAS. **Follow-up:** stamp the epoch inside the same
  Postgres transaction that records the applied config.
- **Pre-existing (outside 002 scope): `AuthConfig`/top-level `Config` derive
  `Debug` with `secret_key`/`session_token_secret`.** Recommend the same
  redacted-`Debug` treatment as `ClusterConfig`.
- **LOW-3** — generic error strings on the RPC decode path (reaches only
  authenticated peers); require `node_id` explicitly rather than defaulting.

## Coverage (T051)

Added formal tests this cycle: idempotency (T023/T027), backlog depth+age
(T025/T028), cluster-API contract + RBAC + apply-fencing (T037/T043/T031),
`/metrics` (T048). Full per-crate ≥80% line coverage still depends on the
live-infra paths (imap/pop3/tls, main.rs wiring) noted in the 001 status; those
remain the coverage gap and are exercised by the e2e cluster harness (V1–V4)
rather than unit coverage.
