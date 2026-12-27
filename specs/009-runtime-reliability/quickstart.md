# Quickstart: validating runtime reliability

Needs Docker, the Rust toolchain and a built `iris`. Use throwaway containers on spare ports, not the shared dev stack.

## Automated

```sh
export IRIS_TEST_DATABASE_URL=... IRIS_TEST_REDIS_URL=...
cargo test -p iris-redis -p iris-db -p iris-workers -p iris-api -- --nocapture
cargo test -p iris-policy     # golden output must be unchanged
```

PG and Redis tests skip silently when a server is missing. Check the output for `skipping` before trusting a pass.

## Manual

1. **Late event store (SC-002)**: stop Redis, start Iris, open Workers: `log-stream` and `dsn` are "waiting". Start Redis: both are "running" within 60 seconds.
2. **No lost suppression (SC-001)**: add a `Bounce` record to `iris.mail.events` and stop Redis right after it is read. Start Redis. The address is on the Suppressions page and `EXISTS suppress:<address>` returns 1.
3. **Lost cache**: run `FLUSHDB` on the throwaway Redis. Within 60 seconds active suppressions are back.
4. **Live settings (SC-004)**: turn automatic suppression off, wait 10 seconds, add another `Bounce`: no suppression.
5. **Upgrade import**: before upgrading, `SET suppress:old@example.com hard-bounce`. After the upgrade it is on the page with source `log-import`.
6. **Quiet outage (SC-006)**: leave Redis stopped for 10 minutes: at most 5 new Worker Errors rows per worker.
7. **Sender's fault**: add a `Bounce` with `550 5.7.1 blocked using zen.spamhaus.org`. It is in Mail Logs and the recipient is not suppressed.
