# Research: Live integrations

Findings are from the code at `38ba633`.

## D1. Injection

**Finding**: `handlers/injection.rs::inject` checks the credential, logs, and returns 202. The message is dropped.

**Decision**: submit over SMTP to an enabled submission listener on the same node, and return 202 only after the final `250`. If the listener requires AUTH, use the injection credential, which is already an SMTP AUTH user there.

**Why not KumoMTA's HTTP injection**: the generated policy has no `http_message_generated` handler. Mail injected that way would skip DKIM signing, mail-class routing and suppression in `smtp_server_message_received`. Adding the handler would change the default policy.

**Listener choice**: `injection.smtp_addr` if set, else the node's first enabled submission listener by name; a wildcard bind is reached on `127.0.0.1`. None: 503.

**Envelope sender**: new optional `sender` field, else the address in the `From` header. Neither: 400.

**Results**: per-recipient. All rejected permanently: 422. All temporary, or connection failure: 503. Mixed: 202 listing the rejected recipients.

**Stub mode**: answers 202 with `"simulated": true`.

## D2. Reload and restart

**Finding**: `/service-control` writes an audit row and an event. `ServiceControlWorker`, which would act on commands, is never started and nothing writes to its stream. `/service/restart` does call the MTA directly.

**Decision**: `/service-control` calls the adapter directly. Add `MtaCommand::ReloadService` using the existing reload hook. It acts on the node serving the request, and the response names it. Remove the unused worker.

## D3. Blocklists

**Decision**: use the existing `hickory-resolver`. Default lists: `zen.spamhaus.org`, `bl.spamcop.net`, `b.barracudacentral.org`, configurable. Spamhaus `127.255.255.x` answers and any DNS failure mean "unknown", because public resolvers are refused by that list.

## D4. Integration modes

**Decision**: `integrations.{mailbox,certificates,notifications}` accept `auto` (default), `live`, `simulated` or `disabled`. `auto` is simulated when `kumomta.stub` is true. Otherwise mailbox is live, while certificates and notifications are live once set up and disabled before.

## D5. Mailboxes

**Finding**: `ImapFetcher` and `Pop3Fetcher` exist but `main.rs` always uses `StubFetcher`, `MonitoringWorker` is never started, probes are never mailed, and pending probes never expire. IMAP errors are reported as internal errors.

**Decision**: a `ProtocolFetcher` picks by account protocol. Probes go out through the D1 path. POP3 has no folders, so a found message is reported as `unknown` placement. Timeout of 30s per account; at most 5 accounts at once.

## D6. Certificates

**Finding**: `request_certificate` discards the PEM and key, then `record_issued` marks the row active. The columns `cert_pem` and `key_pem` are never written.

**Decision**: `instant-acme` (already a declared, unused dependency) with DNS-01. A request creates a `pending` row and returns 202; the leader's worker processes it. State is kept per row so a new leader can continue or restart an order.

**DNS**: trait `DnsProvider { set_txt, remove_txt }`. The only driver is Cloudflare, over its REST API with the existing `reqwest`. The scoped API token needs `Zone:Read` and `DNS:Edit`. The zone is the longest suffix of the domain that the token can see. Records are removed after validation, including after a failure, and only by the record id Iris created. The worker waits until all authoritative servers show the record, at most 5 minutes.

**Rate limits**: retry after 1h, 6h, then every 24h. The test directory is the default until the operator switches.

**Distribution**: a per-node `cert-files` worker compares fingerprints every 60s, writes changed files with an atomic rename (key 0600, owned like DKIM keys), and leaves the rest to KumoMTA (see below). Paths are `/opt/kumomta/etc/tls/<domain>/{fullchain,key}.pem`, which operators enter in the listener. The policy itself does not change.

**Verified in T025** (kumod 2026.12, STARTTLS listener, files replaced by rename): KumoMTA loads a certificate on the first connection and keeps it for 300 seconds. It then reads the files again by itself. A policy change (new config epoch) does not shorten this, and SIGHUP ends the process. So the worker only replaces the files: no reload and no restart. A new certificate is used at once; a renewed one is on every node within about a minute and served at most 5 minutes later, which is harmless with 30 days left.

## D7. Notifications

**Decision**: `lettre` with rustls for email, `reqwest` for webhooks. Webhooks: HTTPS only unless explicitly allowed, no redirects, 10s timeout, header `X-Iris-Signature: sha256=<HMAC of timestamp.body>` plus `X-Iris-Timestamp`. Link-local and loopback targets are refused after DNS resolution.

**Trait**: `Notifier::send_test` becomes `send(&Notification)`, so spec 015 can reuse it.

## D8. Retention

**Finding**: `RetentionRunner::plan` only builds SQL strings and `/retention/run` returns a count of policies.

**Decision**: call `drop_chunks` and compress chunks directly, on the leader, daily and on demand. Table names come from a fixed list, not from the row, because they are part of the SQL text. Deletion starts only after `retention_state.confirmed_at` is set. New installations are confirmed by the migration when `mail_records` is empty.

**Fixed list**: the hypertables `mail_records`, `audit_entries`, `worker_error_logs`, `rspamd_filter_results`. Other tables are rejected on save.

## D9. Leader-only jobs

**Decision**: a `LeaderOnly` wrapper checks `leadership.state().is_leader()` before each tick. Rows are also claimed with `FOR UPDATE SKIP LOCKED`, since leadership can change mid-tick.
