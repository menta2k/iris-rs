# Research: Runtime reliability

Findings are from the code at `38ba633`.

## D1. Atomic bounce + suppression

**Finding**: `LogIngestor::ingest` inserts the mail record, then writes the suppression to Redis only (`SuppressionCache`). If that write fails the entry is retried, but `insert` now returns `false`, so suppression is skipped. The suppression never reaches `suppression_entries`, so the UI cannot show or delete it.

**Decision**: One Postgres transaction writes the mail record, the suppression and a cache-sync marker. Redis is a projection updated after commit.

**Alternatives**: Suppress first, then insert: still two stores and still invisible. A general event outbox: more machinery than one projection needs.

## D2. Keeping Redis equal to Postgres

**Decision**: `suppression_cache_sync(address)` holds addresses whose cache entry may be stale. Every create or delete adds the address in the same transaction. A `suppression-sync` worker reads the *current* durable state per address and sets the key with the remaining TTL, or deletes it. It then removes the marker only if its `version` is unchanged.

**Rationale**: Storing "address is dirty" rather than an operation makes replay, reordering and concurrent nodes harmless. It also fixes two existing faults: deleting one mail-class entry removes the key while another entry is still active, and a failed cache delete is ignored, so the address stays blocked.

**Data loss**: a sentinel key `iris:suppression:seeded` is written after a full seed. If it is missing, all active entries are marked dirty. The key expires after an hour, so the whole list is rewritten hourly: this repairs partial losses that the key cannot show, such as one cluster primary restarting empty.

**Latency**: the ingest path also tries the cache write directly after commit, so the worker is only the backstop.

## D3. Importing Redis-only suppressions

**Decision**: On first start (tracked by a `suppression_import` flag row), `SCAN suppress:*` and insert each address missing from Postgres with source `log-import`, the stored value as reason and the key's remaining TTL as expiry. The sync worker MUST NOT delete any key before the import has completed.

**Risk**: in Redis Cluster, `SCAN` covers one node only. The import must scan every primary. This has its own test against the cluster compose stack. If any primary cannot be scanned the import stays incomplete and retries.

## D4. Reconnecting

**Finding**: `redis_connect` runs once in `main.rs`; on error the log and DSN workers are never spawned. The injection auth cache, the config kicker, the buffer probe and the suppression cache have the same startup-only connection. After a successful start `ConnectionManager` does reconnect.

**Decision**: A `RedisHandle` in `iris-redis` connects on first use and is shared by all of them. Workers receive a handle plus stream names and build their `Consumer` inside `run()`. Failure returns `Err`, and the supervisor retries.

**Backoff**: 1s doubling to 30s with jitter, reset after 60s of healthy running. Today it is a fixed 1s.

## D5. DSN retries

**Finding**: `DsnWorker` leaves failures "pending for retry" but only reads new entries (`>`), so they are never retried. A retry would also insert a second `dsn_messages` row.

**Decision**: Reclaim as the log worker does, and store the stream entry id as `dsn_messages.stream_id` to skip duplicates.

**Concurrency**: `INSERT ... WHERE NOT EXISTS` can race between nodes, for DSNs and for `mail_records`. Both take `pg_advisory_xact_lock` on a hash of the key. A plain unique index is not possible on a hypertable without the time column.

## D6. Poison entries

**Finding**: a log record with valid JSON but no id returns a validation error, which is treated as temporary, so it is retried forever.

**Decision**: `DomainError` validation errors go to `<stream>.deadletter` and are acknowledged. Dependency errors stay pending. If the dead-letter write fails, the entry stays pending instead of being acknowledged as today.

## D7. First connection

**Finding**: the consumer group is created at `$`, so events produced before Iris first connects are skipped.

**Decision**: create new groups at `0`. Existing groups are unaffected. Deduplication makes any overlap harmless.

## D8. Live settings

**Decision**: a `SettingsProvider` in `iris-workers` polls `global_settings` every 5s and serves the last good value. Workers read it per event. No push channel.

**Rationale**: polling meets the 10s target on every node and still works when Redis is down. Before the first successful read, workers wait rather than guess, since a wrong default could suppress addresses.

**Bounce domain**: when non-empty and VERP is enabled it overrides `verp.default_bounce_domain` at policy assembly. Empty keeps the YAML value, so default output is unchanged.

## D9. Soft bounces

**Finding**: the policy filters out `Reception` and `TransientFailure`, and `mail_records` keeps one row per KumoMTA id by design, because KumoMTA gives all events of a message the same id.

**Decision**: count `Expiration` log records and every final failure that D11 calls unclear. A `Delivery` clears the count. Counts live in `soft_bounce_counters` and change in the ingest transaction.

Of the bounce messages, only final failures count (`Action: failed`, or a class-5 `Status` when there is no `Action`): return addresses also receive delay notices and auto-replies. A message that bounces after it was accepted has a `Delivery` first, which clears the count, so such bounces rarely reach the threshold. A delivery clears only failures that happened before it, whatever order the events are processed in.

**Alternative**: forward `TransientFailure`: rejected, since it changes the default policy, multiplies stream volume and would take the id before the final outcome.

## D10. Worker status

**Decision**: the supervisor owns a `WorkerRegistry`. Workers call `ctx.beat()` each loop. Each node upserts its rows into `worker_status` every 10s. "Stalled" is computed when read, so a dead node needs no cooperation.

**Errors**: `worker_error_logs` gets a row when a worker's error text changes, then one per 5 minutes while it persists.

**Backlog**: extend the existing `backlog()` with `XINFO GROUPS` lag, reported as unknown when the server does not provide it.

## D11. Whose fault is a bounce

**Finding**: the log path suppresses on every `Bounce` without looking at the cause. The DSN path suppresses on `BadMailbox`, `BadDomain` and `SpamBlock`. `SpamBlock` is the sender's fault, and `BadDomain` is the fallback for any other 5xx. `classify_bounce` also searches the whole DSN text, so a stray "5." in the message body can decide it.

**Decision**: one pure function, `bounce_fault(text) -> Recipient | Sender | Unclear`, used by both paths. The enhanced status code decides first:

- `Recipient`: 5.1.1, 5.1.2, 5.1.3, 5.1.6, 5.1.10, 5.2.1.
- `Sender`: 5.7.x, 5.1.7, 5.1.8, and any code with a blocklist or spam phrase.
- `Unclear`: everything else, including 5.2.2 (mailbox full).

Without a code, or with a generic 5.0.0, 5.5.0 or 5.4.4, known phrases decide ("user unknown", "no such user", "host or domain name not found", "blocked", "spam"). If both kinds match, the result is `Unclear`. Email addresses are ignored when looking for phrases, and four-part numbers (IP addresses) are never read as codes.

KumoMTA reports the enhanced code in its own field, `response.enhanced_code`, and removes it from the text. Iris dropped that field; it is now kept in the stored response ("550 5.1.1 user unknown"), otherwise the code would never be seen.

For DSNs only the `Status` and `Diagnostic-Code` fields are read, not the body.

**Known gap**: Microsoft answers 5.4.1 for some unknown recipients and for some policy blocks. It is treated as unclear, so such addresses are suppressed at the soft-bounce threshold instead of at once.

**Unchanged**: the stored `classification` values, because the dashboard groups by them.

## D13. Whom a bounce message is about

**Finding** (security review, present before this spec): the return address is signed, but the signature covers only the message id. The address to suppress came from the body of the bounce, which its sender writes. Every recipient of one mail could therefore suppress any address.

**Decision**: look the recipient up in `mail_records` by the signed message id. Without `IRIS_VERP_SECRET`, bounces from the network have no effect. If the record is missing, the entry stays pending for up to 5 minutes, counted from the first attempt, because after an outage the log stream may be behind.

**Alternative**: include the recipient in the signature: rejected, since it changes the return address of all mail, and bounces to addresses already sent would no longer verify.
