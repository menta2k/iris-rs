# Quickstart: check LMTP delivery end to end

Prerequisites: a trial stack with real KumoMTA (as in earlier trials: database, cache, one Iris node with `kumod`) and a Dovecot container with an LMTP listener on port 24 and three users: `anna` (normal), `full` (quota exceeded, temporary answer), and no user `ghost`.

1. Create an inbound route: domain `example.test`, kind LMTP, destination `<dovecot>:24`. Press "Test connection": it reports the greeting.
2. Apply config. The preview shows the route's queue and `use_lmtp = true`; with the route disabled the preview equals the one before the route existed.
3. Send one message to `anna@`, `ghost@` and `full@example.test`.
   - `anna`: the message is in the mailbox once; Mail Logs: delivered, answer `250`.
   - `ghost`: bounced with Dovecot's `550`; the sender gets one bounce; `ghost@example.test` is not in the suppression list.
   - `full`: deferred with `452`, retried alone; after the quota is lifted it is delivered once.
4. Stop Dovecot, send a message, wait, start Dovecot: the message is delivered, nothing bounced.
5. Message Search shows each of the above with its attempts and answers; the provider is "Own routes".
6. Change the port to a closed one: "Test connection" and Self Test both name the fault.
7. Repeat steps 2–3 with traffic shaping switched on (research.md R2).

Automated: `cargo test --workspace` (with `IRIS_TEST_DATABASE_URL` and `IRIS_TEST_REDIS_URL` set), frontend `vitest`, lint and build.
