# Delivering inbound mail to a mailbox server (LMTP)

An inbound route can hand the mail of a domain, or of one address, to a mailbox server such
as Dovecot over LMTP.

## Setting it up

1. **Inbound → Routes → Add**: the domain (or address), Delivery **LMTP**, and as Destination
   the host and port where the mailbox server listens for LMTP, for example
   `mail.internal:24`. An IPv6 address goes in brackets: `[fd00::5]:24`.
2. Press **Test connection** on the route. It tells whether the server answered as an LMTP
   server, or why not. The test is made from the node you are connected to.
3. **Apply config.**

On the Dovecot side, a network LMTP listener is enough:

```
protocols = lmtp imap
service lmtp {
  inet_listener lmtp {
    port = 24
  }
}
```

Allow the port only from the Iris nodes. The connection has no login and no encryption, so
it belongs on a network you trust.

## What to know

- **Mailbox names.** Dovecot is given the full address (`anna@example.com`). If your
  mailboxes are named by the part before `@`, set `auth_username_format = %n` in Dovecot.
  Iris cannot shorten the address: KumoMTA does not send a recipient without a domain.
- **Each recipient has its own result.** A message to three mailboxes can be delivered to
  one, refused for one and put off for one. Mail Logs, Message Search and the investigation
  page show each with the answer of the mailbox server.
- **Retries.** A mailbox that is full, or a server that is down, is tried again after a
  minute, then at growing intervals up to 20 minutes, until the maximum retry time of the
  installation. Nothing is bounced while the server is merely unreachable.
- **No suppression.** A mailbox that the server refuses is not added to the suppression
  list. From this version this also holds for the other kinds of inbound route.
- **Own mail.** Mail of inbound routes is counted as "Own routes" in the provider statistics
  (until now, forwarded mail was counted under the provider of the server it went to).
- **Sending address.** The node connects to the mailbox server from its own address, not
  from a VMTA and not through a proxy. In a cluster every node must reach the server.
- **Self Test** checks every enabled LMTP route from the node that runs it.
- **KumoMTA** must be version 2025.01.23 or newer on every node. An older one cannot speak
  LMTP; the mail of the route would wait with an error in Mail Logs.
- **One server per route.** A second server for the same domain is not supported.
- **One port per server.** Several LMTP routes can use the same server and port. A server
  cannot also be used on another port, or by a forward route: KumoMTA keeps one connection
  setup per server, so Iris refuses such a route when it is saved.
- **Changing routes while mail waits.** Waiting mail belongs to the position of its route in
  the list (sorted by address or domain). Avoid adding or removing inbound routes while a
  mailbox server is down and mail is waiting for it.
- The connection test is written to the audit log.

## API

- `POST` / `PATCH /api/v1/inbound-routes` with `"kind": "lmtp"` and
  `"destination": "host:port"`
- `POST /api/v1/inbound-routes/{id}/test` (`webhook:write`): tries the stored server of an
  LMTP route; answers `{ "ok": true, "greeting": … }` or `{ "ok": false, "reason": … }`
