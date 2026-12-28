# KumoMTA policy parity & mass-mailing throughput (spec 004)

Operator guide for the features added in `004-kumod-policy-parity`. Every feature is
**off by default**: with none of the config below set, the generated policy is
byte-identical to before (the golden/determinism tests enforce this). Each block
renders only when configured.

> **Secrets never enter the rendered policy.** The rendered policy is published
> cluster-wide (via `config_state`), so — exactly like DKIM private keys, which are
> referenced by `key_path` and materialized to a local `0600` file per node — the
> VERP and webhook signing secrets are **read from kumod's environment at runtime**
> and never inlined. The two have different lifecycles:
> - **VERP key** — one server-wide value the operator sets directly as the
>   `IRIS_VERP_SECRET` environment variable (it protects bounce-address integrity,
>   not confidentiality, and the control plane never stores or renders it).
> - **Webhook signing secrets** — per-route, created through the config API, held
>   AES-GCM encrypted at rest, and materialized to a `0600` env file per node (see
>   [Secret materialization](#secret-materialization)) that kumod reads as its
>   `EnvironmentFile`.

## 1. Outbound VERP + bounce capture (US1)

Rewrites the envelope return-path of relayed/outbound mail to a verifiable
`b+<hmac16>.<msgid>@<bounce-domain>` address, so asynchronous bounces come back to a
DSN catcher, are correlated to the original message, and feed the auto-suppress
pipeline.

### In the UI, for the whole cluster

**Operations → Global Settings** (spec 026) needs no work on the nodes:

1. Enter the bounce domain. `bounce.{domain}` gives `bounce.shop.example.com` to mail from
   `shop.example.com`, for every domain with an enabled DKIM key. A subdomain without a key uses
   its nearest parent. Other mail keeps its return address. A fixed domain is used for all mail.
2. Turn on **Signed return addresses** and save.
3. Create the DNS records that the page lists, and check them with **Tools → Self Test**.
   Bounces arrive on port 25, so a listener and the firewall must allow it.
4. **Apply config**. KumoMTA restarts once.

- Iris makes the secret when it is applied first, stores it encrypted, and writes it on each node
  to `iris-return-address.key` next to the DKIM keys. It stays when the setting is turned off,
  so that late bounces are still recognised.
- It replaces the `verp` section below. Bounces to the domains named there, and those signed with
  `IRIS_VERP_SECRET`, are still taken.
- A bounce domain must be used for nothing else. Iris refuses sending domains and the domains of
  inbound routes.
- If KumoMTA cannot read the file, mail keeps its return address, and its log says so.
- Mail handed directly to the HTTP API of KumoMTA is not covered. Mail through Iris is.

### In the configuration file

```yaml
verp:
  enabled: true
  default_bounce_domain: "bounce.example.com"
  hmac_len: 16                       # hex chars of the authenticator (8..=64)
  domain_map:                        # optional per-From-domain overrides
    - { from_domain: "shop.example.com", bounce_domain: "bounce.shop.example.com" }
```

- The HMAC key is **not** config — it is one server-wide value the operator sets as
  the `IRIS_VERP_SECRET` environment variable, read by kumod to mint return-paths.
  Set the **same value** in the iris `dsn` worker's environment: only a bounce to a
  return-path signed with it can suppress anyone (SC-002). If it is unset there,
  bounces are recorded but suppress nobody (an error is logged at startup).
- The signature proves which message bounced, not for whom, and everyone who
  received a mail knows one. So the address that gets suppressed is the recipient of
  that message in Mail Logs; the one named in the bounce is not trusted. A bounce
  whose message is not in Mail Logs waits up to 5 minutes for it (both may be
  catching up after an outage) and is then recorded without effect.
- The key is anti-forgery, not confidential: to rotate it, set a new value in both
  environments and restart; previously-minted in-flight return-paths stop verifying.
- The policy accepts inbound mail addressed to any configured bounce domain
  (`relay_to`) and routes it to the `iris_dsn_catcher` queue.

## 2. Mass-mailing throughput & deliverability (US2)

```yaml
throughput:
  cluster_throttles: false           # share egress rate limits across nodes (needs cluster + redis)
  pinned_pools: []                   # pools whose source IP is pinned per-message (stable across retries)
  max_connections_per_source: 0      # 0 = kumod default
  connect_timeout: ""                # e.g. "20s"; empty = kumod default
  greeting_timeout: ""               # → kumod banner_timeout
  mail_from_timeout: ""
  rcpt_to_timeout: ""
  data_timeout: ""
  idle_timeout: ""
  shaping_enabled: false             # kumod traffic-shaping automation + IP warmup
  shaping_files: []                  # e.g. ["/opt/kumomta/etc/shaping.toml"]
  shaping_tsa_url: ""                # TSA daemon URL, e.g. "http://127.0.0.1:8008"
```

- **Cluster throttles** can also be turned on for all nodes in the Operations Console. They engage only when clustering + redis are both configured;
  single-node behavior is unchanged. kumod owns the shared counters in redis.
- **Source pinning** keeps a message on one source IP across all retries (a stable
  weighted hash of the message id), improving reputation consistency. Single-source
  or unlisted pools are unaffected.
- **Shaping** uses kumod's shaping helper. When enabled, shaping owns
  `get_egress_path_config` and **subsumes** the manual timeouts above; kumod will not
  load unless the listed shaping files exist.

## 3. Log transport (US3)

```yaml
kumomta:
  log_transport: "http"              # "http" (default) | "redis_stream"
  log_stream_name: "iris.mail.events"
```

`redis_stream` XADDs log records straight to the stream the `log-stream` worker
already consumes (byte-identical `record` payload), avoiding a per-record HTTP POST
on the mass-mailing path. Requires `data.redis` configured.

## 4. Inbound maildir + webhook delivery (US4)

Inbound routes are DB-managed (`webhook:*` RBAC). Each route has:

- `type`: `maildir` | `forward` | `webhook`
- `destination`: an absolute maildir path (templated with `domain_part`/`local_part`)
  or an `http(s)` webhook URL
- `match_kind`: `address` (exact `user@domain`) | `domain` (default). **Address routes
  take precedence** over domain routes (FR-033).
- `webhook_sign`: when true, each webhook POST carries an `X-Iris-Signature` =
  HMAC-SHA256 over the raw `message/rfc822` body. A non-2xx response raises so kumod
  retries on the message schedule. The secret is read at runtime from
  `IRIS_WEBHOOK_SECRET_<route-index>` (never inlined).
- maildir files are written `0600` in `0700` dirs.

## 5. Rspamd scan enrichment (US5)

```yaml
rspamd:
  base_url: "http://localhost:11334"
  stub: false
  add_headers: false                 # stamp X-Spam-Score / X-Rspamd-Action / X-Spam*
  result_stream: ""                  # Redis stream for per-scan result rows
```

Only affects scanning-on inbound routes (`spam_scan` = `tag`/`enforce`). The scan
sends `From`/`Rcpt`/`Deliver-To` probe headers to `/checkv2`, stamps verdict headers
when `add_headers`, and streams one result row `{msgid, action, score, sorted
symbols, reason}` to `result_stream`. **The scan path is strictly fail-open**: any
scanner or transport error yields a benign verdict, so a scanner outage never blocks
or drops mail.

## Secret materialization

iris does not spawn kumod; it writes the policy file and pokes a reload/restart
hook. Secrets reach kumod through its environment, by two paths:

- **`IRIS_VERP_SECRET`** — set directly by the operator (deployment tooling,
  systemd `Environment=`/`EnvironmentFile=`, etc.). The control plane never writes
  or sees it. Set the same value in the iris dsn worker's environment.
- **`IRIS_WEBHOOK_SECRET_<n>`** — per-route signing secrets. These are created
  through the config API and held AES-GCM encrypted at rest; on apply, each node
  writes them to a `0600` env file (`iris_secrets::write_env_file`) that kumod reads
  as `EnvironmentFile=`:

  ```
  IRIS_WEBHOOK_SECRET_0=...
  IRIS_WEBHOOK_SECRET_1=...
  ```

  The index `<n>` matches the webhook route's render order in the applied snapshot.
  Rotating a webhook secret is: update the encrypted store → re-materialize the env
  file → reload kumod.

## Determinism & safety invariants

- Unconfigured features emit nothing; the default rendered policy is byte-identical.
- Secrets (VERP, webhook) and DKIM private keys never appear in the rendered policy
  or the published snapshot (enforced by `secret_safety.rs`).
- Policy generation stays deterministic, previewable, and lint-gated.
