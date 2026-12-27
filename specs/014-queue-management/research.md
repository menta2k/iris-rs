# Research: Queue management

Measured on kumod 2026.12.14.

- **D1 Durations.** A suspension without `duration` lasts 5 minutes (`GET` shows `4m 59s`). `10years` is accepted. A bounce without one lasts 5 minutes too; with `1s` all waiting mail was bounced and a message sent 3 s later stayed in the queue.
- **D2 Wanted suspensions in the database.** kumod keeps them in memory only. Each node compares every few seconds and adds or removes. Only suspensions whose reason starts with `iris:` are ever removed, so an administrator's own `kcli suspend` is left alone.
- **D3 Commands through PostgreSQL.** The nodes' administration ports are on 127.0.0.1. PostgreSQL is already how nodes coordinate. Rejected: calls between nodes, which need new ports and credentials.
- **D4 Retry.** `POST /api/admin/rebind/v1` with `always_flush: true` and empty `data`. It writes `AdminRebind` events, which 012 no longer takes for a result.
- **D5 Age.** `inspect-sched-q` samples messages with `due`, but no creation time. Message ids are time-based UUIDs, so the time is in the id. It is the oldest of up to 100 sampled messages and shown as "at least".
- **D6 Growth.** One history row per queue every 5 minutes, kept for 24 hours, for queues with mail.
- **D7 Last error.** From `mail_events` (012). kumod does not report it otherwise.
- **D8 Exact names.** Suspend and bounce accept `queue_names`, which match exactly and win over `domain`, `tenant` and `campaign`. Without them, an action on the queue `example.com` (mail without a pool) also hit `pool@example.com` of every pool, which is what Iris did until now. Rebind ignores `queue_names`, so a retry of a queue without a pool includes the pools' queues of that domain; nothing is lost by that. `GET` of the suspensions does not show `queue_names`, so Iris writes its own id and the queue into the reason.
- **D9 After a suspension.** Held messages wait for their next regular attempt, which can be 20 minutes or more away. Iris therefore retries them when it ends a suspension.
