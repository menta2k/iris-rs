# Quickstart: validating live integrations

Use throwaway containers: Postgres, Redis, a kumod from `tests/e2e-behavior`, GreenMail (IMAP/POP3), Pebble (ACME test authority) with `pebble-challtestsrv`, and a mock Cloudflare API that writes to it.

## Automated

```sh
cargo test --workspace -- --nocapture     # no "skipping" lines
cargo test -p iris-policy                  # golden output unchanged
```

## Manual

1. **Injection (SC-002)**: inject 1,000 messages and restart kumod midway. Every 202 has a mail record. With kumod stopped the answer is 503.
2. **Signed**: an injected message has a DKIM signature and the expected egress pool.
3. **Reload**: press Reload; the kumod log shows it and the page names the node.
4. **Blocklist**: `127.0.0.2` is listed. With DNS blocked the answer is unknown.
5. **Probe**: verify a GreenMail account and send a probe; it shows inbox. A wrong password shows a reason.
6. **Certificate**: request one from Pebble. `openssl s_client -starttls smtp` shows it on every node. Press Renew; the fingerprint changes.
7. **Failed renewal**: stop Pebble and press Renew. The old certificate is still served and the error is visible.
8. **Notification**: test an email and a webhook channel; verify the signature.
9. **Retention**: on an upgraded database, Run returns 409 until confirmed; then old chunks are gone.
10. **Secret scan (SC-005)**: search responses, logs, audit rows and policy for the test secrets: no hits.

Before production, repeat step 6 with the real Cloudflare zone against Let's Encrypt staging. The owner supplies the scoped token; it is never committed.
