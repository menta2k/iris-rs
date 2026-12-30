# Configuration

iris-rs reads process configuration from a YAML file (see
`configs/iris.example.yaml`) with environment-variable overrides. Operational
settings that change at runtime live in the database (`global-settings`).

## Process config (YAML + env)

| Concern | YAML | Env override |
|---------|------|--------------|
| Database DSN | `database.dsn` | `IRIS_DATABASE_DSN` / `IRIS_DATABASE_URL` |
| Database servers: the primary and its [standby](standby-database.md), separated by a comma | `database.hosts` | `IRIS_DATABASE_HOSTS` |
| Redis address | `redis.addr` | `IRIS_REDIS_ADDR` / `IRIS_REDIS_URL` |
| Session secret | `auth.session_token_secret` | `IRIS_SESSION_SECRET` |
| Secrets cipher key (AES-GCM, 32 bytes) | — | `IRIS_CIPHER_KEY` / `IRIS_MONITORING_KEY` |
| kumod config path | `kumomta.config_path` | — |
| Restart of kumod, set up by `iris kumomta install` | `kumomta.restart_socket` | `IRIS_KUMOMTA_RESTART_SOCKET` |
| kumod restart hook | `kumomta.restart_command` / `restart_url` | — |
| Stub mode | `kumomta.stub`, `rspamd.stub` | `IRIS_KUMOMTA_STUB` |
| Bootstrap owner | — | `IRIS_BOOTSTRAP_ADMIN_EMAIL` / `IRIS_BOOTSTRAP_ADMIN_PASSWORD` |
| Own port for injection over HTTP | `injection.http_addr` | `IRIS_INJECTION_HTTP_ADDR` |
| Address for injected mail | `injection.smtp_addr`, `smtp_auth`, `tls_insecure` | `IRIS_INJECTION_SMTP_ADDR`, `IRIS_INJECTION_SMTP_AUTH`, `IRIS_INJECTION_TLS_INSECURE` |
| Integrations | `integrations.mailbox`, `certificates`, `notifications` | `IRIS_INTEGRATIONS_MAILBOX`, `IRIS_INTEGRATIONS_CERTIFICATES`, `IRIS_INTEGRATIONS_NOTIFICATIONS` |
| Additional trusted authorities | `integrations.ca_file` | `IRIS_INTEGRATIONS_CA_FILE` |
| Optional LLM | — | `IRIS_LLM_API_KEY` / `IRIS_LLM_ENDPOINT` / `IRIS_LLM_MODEL` |

Required secrets are validated at startup; absent secrets fail fast. No secret
is ever logged or returned in an API response.

## Global settings (DB, runtime)

`GET/PUT /api/v1/global-settings`, or **Operations → Global settings**. Changes are
validated and audited.

| Setting | Meaning | Default | Takes effect |
|---------|---------|---------|--------------|
| `auto_suppress_hard_bounces` | Suppress when the recipient does not exist or is disabled | on | within 10 seconds |
| `suppression_ttl_secs` | Lifetime of new automatic suppressions, up to 10 years; 0 never expires | 30 days | within 10 seconds |
| `soft_bounce_threshold` | Suppress after this many final failures of unclear cause without a delivery in between, up to 1000; 0 is off. Failures over 30 days apart are not added up | 5 | within 10 seconds |
| `fbl_require_verification` | Complaints suppress only if their feedback loop is verified | on | within 10 seconds |
| `bounce_domain` | Where bounces come back to: a domain, or a pattern such as `bounce.{domain}` for one per sending domain. If only `verp.enabled` turns signing on, it must be a domain, and empty uses `verp.default_bounce_domain` | empty | after Apply config |
| `signed_return_addresses` | Mail gets a signed return address at the bounce domain, on every node. See [policy-parity-004.md](./policy-parity-004.md#in-the-ui-for-the-whole-cluster) | off | after Apply config |
| `cluster_throttles` | All nodes count sending limits together, through Redis: the numbers of a [warm-up](./kumomta-config.md#warm-up-of-a-new-address) and, if it is set, `throughput.max_connections_per_source`. Without it, each node gets an equal part. While Redis is down, mail of a warm-up waits; with `max_connections_per_source`, all mail does. Also on if `throughput.cluster_throttles` is; no effect without a cluster | off | after Apply config, which restarts KumoMTA |

While Postgres is down, each node keeps using the settings it read last.

## Names of routing rules

Each routing rule has a unique `name`. Mail Logs record it with every message as `routing_rule`: the
name at that time, empty if no rule matched, `null` if it is not known (inbound mail, or mail from
before the first Apply config after the update to v0.12.0).

## Default route

`GET/PUT /api/v1/default-route` with `{"egress_pool": "name"}`, or **Routing Rules → Default
route**: the VMTA group or VMTA for outgoing mail that no routing rule matches, on every node.
It takes effect after Apply config, also for mail that waits in the queue or came through the
HTTP API of KumoMTA.

- Without one, such mail leaves from the address and with the name of the machine. The
  self-test warns about that.
- It follows a rename. Iris refuses to disable it, and to take the last enabled VMTA from it.
- If it cannot send for another reason, for example after a restore, mail is sent as without
  one. The page and the self-test say so.
- Mail that an inbound route forwards to another server does not use it, because that server
  may be internal.
- With a group in `throughput.pinned_pools`, waiting mail keeps the group that it was given.

## Injecting mail (`POST /api/v1/inject`)

For the format of GreenArrow or the Go version, and for an own port, see
[Mail over HTTP](greenarrow-injection.md). The following applies to all three paths.

Iris submits the message over SMTP, so signing, routing, suppression and the allowed
From domains apply as for any other mail. The answer is `202` only after KumoMTA has
taken the message; `503` means try again, `422` that the message is refused (the other
two paths have their own answers).

Iris connects to `127.0.0.1` and the first enabled submission listener of its node.
Set `injection.smtp_addr` if

- KumoMTA runs in another container or on another host, or
- the only submission listener is bound to a specific address other than loopback.
  KumoMTA then sees that address as the client, so add it to the listener's relay
  allow-list or set `smtp_auth: true`.

Connections to other hosts are encrypted and the certificate is checked, unless
`tls_insecure` is set. With `smtp_auth`, inbox probes sign in with the first enabled
injection credential. A listener that requires a password is preferred, because the
allowed From domains only apply there. If the connection breaks before the answer, KumoMTA may still
have taken the message, and trying again can send it twice.

Iris does not limit how often a client can try passwords, here or at login. If
injection is reachable from outside, limit requests per address in the reverse
proxy. Refused attempts are logged as `injection refused`.

## Integrations

`GET /api/v1/integrations` and a badge on each page tell whether an integration is
live, simulated or disabled, and why. Values for `mailbox`, `certificates` and
`notifications`:

| Value | Meaning |
|-------|---------|
| `auto` (default) | Live, once what is needed is set up. Simulated if `kumomta.stub` is on |
| `disabled` | Off; its functions answer with `409` |
| `simulated` | Only pretends. Results carry `simulated: true` |

- **Certificates**: see [certificates.md](./certificates.md).
- **Inbox accounts** use IMAP or POP3 over TLS. Probes are looked for until they
  arrive, for 24 hours at most.
- **Blocklists** (`integrations.blocklists`): most refuse queries through public DNS
  resolvers such as 8.8.8.8, which shows as *unknown*. Use a resolver of your own.
  *Not listed* is only shown if the list also answers for its test entry `127.0.0.2`.

## Notifications

**Operations → Notifications**. Channels receive what the [alert rules](#alerts) send, and tests.

- **Email** goes through any SMTP server. A password is only sent encrypted, and has
  to be entered again if the server changes.
- **Webhooks** receive JSON with `id`, `event`, `subject`, `text` and `sent_at`, and for
  alerts `incident` with `id`, `rule`, `subject`, `severity`, `state`, `value` and
  `started_at`. The same `id` twice is the same notification. To
  verify one, compute the HMAC-SHA256 of `<X-Iris-Timestamp>.<body>` with the signing
  secret and compare it to `X-Iris-Signature` (`sha256=<hex>`). Reject old timestamps.
- The mail server for email may be in a private network; a channel's test shows its
  answer to whoever may change settings.
- Users without the right to change settings see only the host of a webhook.
- Webhooks must use HTTPS, are not redirected, and cannot reach private addresses.
  `webhook_allow_http` and `webhook_allow_private` relax the first and the last.
  Link-local addresses are always refused.

## Alerts

**Monitoring → Alerts** shows problems that Iris noticed, **Monitoring → Alert Rules** what
it watches. A new installation has 13 rules. They record incidents at once, but
**nobody is told until you choose a channel** in each rule.

- An incident starts when the condition lasts as long as the rule says. It ends when the
  condition was over for as long, at least 2 minutes. Each is notified once. If sending
  fails, it is tried again for an hour; the incident shows this.
- A reminder, if the rule has one, is sent until somebody acknowledges the incident.
- A silence is for a rule, a name (such as a node), or both, for up to 30 days. Incidents
  are recorded meanwhile. If the problem outlasts the silence, it is notified then. The
  same applies to nodes in maintenance. The end of an incident is always sent to channels
  that heard of its start.
- An incident shows the configuration versions, deployments and maintenance from 24 hours
  before it.
- If Iris cannot tell, for example because statistics are late or a node does not report
  its queues, nothing starts and nothing ends. The same applies to a rate if a provider now
  gets fewer messages than the rule asks for, until it had too few for a day (complaints:
  two days).
- A rule has at most 20 incidents at the same time. Further problems follow when one ends.
- If a notification cannot be sent, a test of the channel shows the reason.

What the conditions mean:

| Condition | Bad when |
|---|---|
| Worker stalled | a worker fails or does not report, while its node does |
| Node not seen | Iris of a cluster node does not report for a minute, or its KumoMTA does not answer |
| Configuration not taken | a node uses another configuration than the applied one; not during a rollout |
| Bounces, deferrals | percent of messages in this hour and the one before, per provider or VMTA |
| Complaints | percent of delivered messages in 24 hours |
| Warm-up paused | Iris paused the [warm-up](./kumomta-config.md#warm-up-of-a-new-address) of a VMTA |
| Blocklists | an address of a VMTA is on a list of `integrations.blocklists`; checked every 4 hours |
| Suppressions rising | at least 50 new ones in an hour and more than 5 times the average of 7 days; manual ones and imports do not count |

Alerts need the database and a leader. To hear when Iris itself is down, also watch
`GET /health` and `GET /health/traffic` from outside.

## Retention

**Operations → Retention**. Once a day one node compresses and deletes data as set
there; tables without a policy are kept for ever.

- After an upgrade from a version before spec 010, nothing is deleted until an
  administrator chooses **Allow deleting** once.
- Data is stored in chunks of 7 days. A chunk is deleted when all of it is too old, so
  data can stay up to 7 days longer than set.
- Compression needs the Community edition of TimescaleDB. Without it the run reports
  an error for compression, but still deletes.
- The audit log is kept for at least 90 days, so that nobody can remove their traces.
- `mail_events` holds receptions and failed attempts, if
  [message details](./kumomta-config.md#message-details) are recorded. By default they
  are compressed after 2 days and deleted after 30.
- Searching compressed data by address is slower. With 10 million messages and 10 million
  events, Message Search took 2 seconds for 30 days if everything older than 2 days was
  compressed, and 5 to 8 seconds for 90 days. Without compression it took milliseconds.
- Keep `mail_records` for at least a week: bounces are matched with them.
