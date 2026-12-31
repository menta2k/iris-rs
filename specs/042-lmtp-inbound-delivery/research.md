# Research: LMTP delivery for inbound routes

## R1. Can KumoMTA deliver a route's queue over LMTP? (to prove first)

- **Decision**: the route's queue uses `protocol = { smtp = { mx_list = { '<host>' } } }` and the egress path of that queue sets `use_lmtp = true`, `smtp_port = <port>`, `enable_tls = 'Disabled'`.
- **Rationale**: KumoMTA documents `use_lmtp` on `make_egress_path` since 2025.01.23: it speaks LMTP (RFC 2033) instead of ESMTP. It is the only LMTP support KumoMTA has; there is no `lmtp` protocol in `make_queue_config`.
- **To prove**: (a) the path handler can recognise the route's queue (by the `domain` argument `iris_route_<n>`, also when a group prefixes it as `<tenant>@iris_route_<n>`); (b) `mx_list` with a literal IP and with a host name; (c) the production KumoMTA version is new enough: Iris must refuse to apply, with a clear message, if `kumod --version` is older.
- **Alternatives considered**: `custom_lua` delivery with an LMTP client written in Lua (no socket client suited to it in KumoMTA's Lua API, and it loses KumoMTA's connection handling); a delivery helper in Iris fed by a webhook (works with any version but adds a moving part and its own retry state: the fallback only if R1 fails).

## R2. The two path handlers

- The policy registers `get_egress_path_config` either as `iris_shaper.get_egress_path_config` (traffic shaping on) or as its own function. The LMTP settings must apply in both.
- **Decision**: wrap: when at least one LMTP route exists, the registered handler first checks the route queues and returns the LMTP path, otherwise calls what was registered before. Rendered only when an LMTP route exists (FR-013).

## R3. Per-recipient results

- KumoMTA stores and queues one message per recipient, so every LMTP transaction has one `RCPT TO` and one answer after `DATA`. Each recipient therefore already has its own delivery, bounce or retry and its own log record. No batching is configured for route queues.
- **To prove in the trial**: three recipients, three answers (250, 550, 452), three separate results; a `4xx` after `DATA` is retried alone.

## R4. Mailbox named by the local part (FR-007)

- LMTP `RCPT TO:<anna>` without a domain. Unknown whether KumoMTA sends a recipient without a domain, or whether changing the envelope recipient in the policy keeps the logs readable.
- **Decision**: try in the trial. If KumoMTA cannot, the option is dropped from this version and the guide says to set `auth_username_format = %n` in Dovecot, which does the same on the mailbox server. The spec's FR-007 is then marked as not built.

## R5. No sending IP, no proxy

- Route mail for a mailbox server on the internal network must not leave through a VMTA's public IP or its SOCKS proxy.
- **Decision**: the LMTP queue sets no `egress_pool`, unlike `forward`, so KumoMTA connects from the node itself. A routing rule that matches the same recipient does not apply: inbound routes are decided first, as today.

## R6. Suppression and classification

- Deliveries of `forward` routes are already classified; check how `Bounce` records of a route queue are treated by the suppression engine (spec 037) and the provider table (`internal`).
- **Decision**: records whose queue is a route queue of kind `lmtp` are provider `internal` and never suppress (FR-010). The existing rule for route queues is extended, not copied.

## R7. Connection test

- **Decision**: a small LMTP probe in Iris: connect, read the `220` greeting, send `LHLO <node name>`, expect `250`, `QUIT`; 10 second limit in total. Used by the route's test action (on the node that serves the request) and by Self Test (on every node, as its other checks).
- **Security**: the probe target is always the stored destination of an existing route; the request carries no host.

## R8. Retry time

- **Decision**: no own retry settings: the route queue takes the global maximum retry time (spec 037) like other queues, and KumoMTA's default intervals.

## Outcome (2026-12-31, trial with KumoMTA 2026.12.14 and Dovecot 2.3.21)

- **R1 confirmed.** Queue `mx_list = { '<host>' }` plus egress path `use_lmtp = true, smtp_port, enable_tls = 'Disabled'` delivers into Dovecot. `get_egress_path_config` receives `domain = 'iris_route_<n>'`, `egress_source = 'unspecified'`, `site_name = 'mx_list:<host>'`. A bare IPv4 address in `mx_list` works.
- **R2.** Built as planned; with shaping on only the policy test covers it.
- **R3 confirmed.** One message to three mailboxes made three LMTP connections and three results: `250 … Saved`, `550 5.1.1 User doesn't exist` (at `RCPT TO`), `452 4.2.2 Mailbox is full` (after `DATA`), the last retried alone and delivered once after the mailbox had room. With Dovecot stopped the message waited and was delivered after the start; nothing bounced.
- **R4 not possible.** `msg:set_recipient('anna')` fails: KumoMTA requires a domain. FR-007 is dropped.
- **R5.** No `egress_pool` on the queue: KumoMTA connected from the node's own address.
- **R6.** Done for every route queue (`iris_route_<n>`, also `<tenant>@iris_route_<n>`), by the queue name of the log record.
- **R7.** Built in `crates/iris-selftest/src/lmtp.rs`; run by the node that serves the request.
- **R8 changed.** `retry_interval = '60s'`, `max_retry_interval = '20m'`: KumoMTA's default first retry is 20 minutes, too long for an own server that restarts.
- **Version gate dropped.** Iris has no knowledge of KumoMTA's version; documented instead.
- **Policy format 8** when an LMTP route exists: an older node would not give the route a queue and would send its mail out by MX.
- **After the review:** a delivery on a route queue no longer clears the failure history of the address; the test action is audited; Self Test lists LMTP routes only to users with `webhook:read`; hosts that resolvers read as numbers (`127.1`) are refused. Not verified live: whether two queues to one server share KumoMTA's path settings (the site name carries neither port nor protocol). Iris therefore refuses a route that would use a server with another port or delivery. Known and unchanged: `iris_route_<n>` is positional, so changing the list of routes while mail waits can hand that mail to another route.
