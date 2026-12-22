# Security review — spec 002 cluster-HA (T051)

Read-only security review of the cluster-HA feature's security-sensitive code
(inter-node RPC auth, config-apply fencing, the injection-auth cache, cluster
RBAC, and cluster config handling). **No CRITICAL findings.** 2 HIGH, 3 MEDIUM,
3 LOW; all are now fixed except the architectural LOW-2, tracked below with rationale.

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
| HIGH-1 (confidentiality) | HIGH | Peer URLs were not required to be `https`, so authenticated RPC payloads could travel in the clear | New `cluster.allow_insecure` knob (default **false**): when clustering is enabled, every peer URL must be `https://` (TLS terminated by the deployment's mesh/sidecar/LB); `IRIS_CLUSTER_ALLOW_INSECURE=true` opts out for a trusted network / local testing. The e2e harness sets the opt-out explicitly. |
| LOW-3 | LOW | Decode-path errors echoed serde detail to the peer; `node_id` was defaulted | Decode failures now log the detail server-side (`tracing::warn`) and return a generic `malformed request body`; `RaftRpcServer::new` already takes `node_id` explicitly (HIGH-1 target binding) |
| Pre-existing | — | `AuthConfig`/`Config` derived `Debug` with `secret_key`/`session_token_secret`; `RedisConfig.password` and `DatabaseConfig.dsn` likewise exposed | Manual redacted `Debug` for `AuthConfig`, `RedisConfig` and `DatabaseConfig`; `Config`'s derived `Debug` now leaks nothing (test `debug_output_redacts_all_secrets`) |

| LOW-2 (partial — detection) | LOW | The fence CAS and the apply are not one atomic step, so a leader deposed mid-apply writes its local kumod once at a now-stale term | After a granted apply, the handler re-reads the fence epoch (`superseded_during_apply`): if a newer leader bumped it during render/MTA, the apply is surfaced as a 409 + `warn` log so the race is observable and reconcilable, instead of the node silently believing it is authoritative. No-op for single-node (shim epoch never advances). |

## Tracked residuals (documented, not fixed here)

- **LOW-2 — fencing residual window (physical, architectural).** The *detection*
  above makes a mid-apply supersession observable, but the deposed leader's single
  local write to its own kumod (a filesystem + process mutation) still happens and
  cannot be rolled back — the fenced resource is not Postgres, so no DB transaction
  can make the apply atomic with the fence. Fully closing it would require the MTA
  apply itself to carry and check the fencing token (e.g. kumod reconciling against
  a stored term), a larger design change disproportionate to a LOW-severity,
  single-write window on this private, authenticated, single-writer path. The
  window still closes for the cluster as a whole when the new leader performs its
  own CAS and apply.

## Coverage (T051)

Added formal tests this cycle: idempotency (T023/T027), backlog depth+age
(T025/T028), cluster-API contract + RBAC + apply-fencing (T037/T043/T031),
`/metrics` (T048). Full per-crate ≥80% line coverage still depends on the
live-infra paths (imap/pop3/tls, main.rs wiring) noted in the 001 status; those
remain the coverage gap and are exercised by the e2e cluster harness (V1–V4)
rather than unit coverage.
