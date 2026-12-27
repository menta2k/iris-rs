# KumoMTA Policy Generation

iris-rs compiles the operator's configuration into a KumoMTA Lua policy
deterministically (constitution Principle V).

## Pipeline

1. **Assemble** a typed `ConfigSnapshot` from the repositories (listeners,
   VMTAs, groups, routing rules, DKIM signers, TLS policies, inbound routes).
2. **Sort** every collection by a stable key — identical desired state yields
   byte-identical output.
3. **Render** via minijinja (`templates/policy.lua.jinja`) with whitespace
   control and a normalized trailing newline.
4. **Lint** by parsing the output with `full_moon`. A policy that does not parse
   as valid Lua is never applied.
5. **Checksum** twice with SHA-256: the full content, and just the
   `kumo.on('init')` block.

## Preview / apply

- `GET /api/v1/kumo-config/preview` → `content`, `checksum`, `init_checksum`,
  `lint_issues`, `valid`, `revision`, the `changes` since the active version and, in a
  cluster, which `nodes` change and which need a restart.
- `POST /api/v1/kumo-config/apply` → writes via the `MtaAdapter` and reloads or
  restarts: a changed **init-block** checksum requires a restart; any other
  change is a reload. The apply is audited.
- `GET /api/v1/kumo-config/status` reports drift + whether a restart is pending.

**Apply only what you reviewed.** `revision` identifies everything that Apply would
install. Send it back as `expected_revision`, optionally with a `note`:

```json
{ "expected_revision": "786ec4ec…", "note": "more relays for the shop" }
```

If anything changed in between, the answer is `409 REVISION_CHANGED` and nothing is
applied. The web interface always does this. Without a body Apply works as before and
the audit entry says that no revision was given.

## History, comparison and restore

Every Apply that changes something is saved as a version, together with who applied it
and the note. The latest 200 and the active one are kept. See **Sending → Config
History**, or the API under `/api/v1/kumo-config`:

| Request | Result |
|---|---|
| `GET versions`, `GET versions/{n}` | the list; one version with its policy |
| `GET diff?from=3&to=pending` | changed fields and policy text; each side is a version or `pending` |
| `GET versions/{n}/restore-plan` | what a restore would do; changes nothing |
| `POST versions/{n}/restore` | does it, if `base_revision` is still that of the plan |

A restore changes the *saved* configuration, all or nothing. Mail is not affected
until you review and apply it.

- Listeners, VMTAs, groups, routing rules, DKIM domains and inbound routes that were
  added since are **disabled**, not deleted. TLS policies cannot be disabled, so they
  are **deleted**.
- A restore is refused if something it needs no longer exists: a DKIM key, a node, a
  webhook secret, an SMTP user, or the password in a webhook address.
- **Not restored:** SMTP users, so that a login you switched off stays off, and
  everything from the configuration file. The plan lists what differs.
- It needs `vmta:write`, plus `routing:write`, `dkim:write` or `webhook:write` if it
  changes such entries. In a cluster only the leader restores.

Versions contain no keys and no passwords. User info, query and fragment of addresses
(Redis, webhooks) are replaced by `***` before a version is saved. A secret in the *path*
of a webhook address stays visible, as it is in the preview: use a signed webhook instead.

## Reload vs restart

The init block holds listeners + process-level setup that kumod only re-reads on
restart. Everything else (queues, egress, DKIM signing, TLS policy) is
reload-safe. The dual checksum distinguishes the two automatically.

## Message details

**Monitoring → Message Search** finds a message by recipient, sender or id and shows what
happened to it. By default only results are recorded: delivered, bounced, expired or
refused. **Operations Console → Global Settings → Record message details** adds the
reception, every failed attempt with the answer of the other server, and requeueing.

- The policy then stops leaving out these log records, so the setting takes effect after
  **Apply config**. KumoMTA reloads and does not restart.
- They are stored in `mail_events`, apart from the results. They do not count as bounces
  and suppress nobody.
- An event takes about 800 bytes before compression, and a message has 1 to 3 more
  events. The page shows an estimate from the mail of the last week.
- **In a cluster, update all nodes first.** A node with an earlier version would store
  receptions as results.
- Bounce messages and complaints are shown only if the signed return address (VERP)
  proves which message they are about.

API: `GET /messages?recipient=…` and `GET /messages/{id}` with `mail:read`,
`GET /messages/storage-estimate` with `settings:read`.

## Queues

**Operations → Queues** needs `queue:read`, actions need `queue:control`. Every node
reports the queues of its own KumoMTA every 20 seconds and carries out actions within
about a second. If a node does not answer, the page says how old its numbers are.

- **Suspend** holds the mail of a queue until you resume it or for up to a year. New mail
  is accepted and waits. Iris stores the suspension and restores it a few seconds after a
  restart of KumoMTA; in these seconds some mail can go out. A node that does not answer
  follows as soon as it does. When a suspension ends, waiting mail is tried at once.
- **Retry now** makes all waiting messages of the queue due. For a queue without a pool it
  includes the queues that pools have for the domain, because KumoMTA cannot tell them
  apart here.
- **Bounce** returns what is waiting now as failed. It cannot be undone. Mail that arrives
  later is not affected. A node that does not answer within 10 seconds does not do it later.
- **Oldest** and **Next attempt** come from up to 100 messages of a queue; there can be
  older ones. The 30 largest queues of each node are looked at every 20 seconds, the
  others in turn. What was found is used for up to 10 minutes.
- **Why mail is waiting** needs [message details](#message-details).

Suspensions made with KumoMTA's own tools are shown and left alone. **Resume** ends those
that were made for exactly this queue. One for a whole domain holds the queues of all
pools, so Iris does not end it: the action fails and names the command that does.

A suspension on all nodes also holds on nodes that are added later. If you resume a queue
on one node, it stays suspended on the others. If a queue is suspended both on all nodes
and on one, the later end counts.

A node that was removed or renamed stays on the page for 7 days, and actions on all nodes
wait for it. Choose **Forget this node** next to its warning to remove it at once.

## Provider statistics

**Overview → Providers** counts mail per hour, mailbox provider and sending VMTA. One node
updates the counts every minute.

- The provider comes from the name of the server that KumoMTA connected to, else from the
  mail servers of the domain, else from the domain itself. So a company domain hosted at
  Google counts as Google. Servers that Iris does not know count as "Other". The list is in
  `crates/iris-core/src/provider.rs`.
- Delivery rate: delivered / (delivered + bounced + expired). Bounce rate: bounced / the
  same. Deferral rate: failed attempts / all attempts. Complaint rate: complaints /
  delivered.
- A rate that cannot be known is shown as such, never as 0. Deferrals need
  [message details](#message-details), and the rate covers only the hours with them. Complaints need feedback loops; not every provider
  sends them, and Google does not.
- A complaint counts for the provider and VMTA of its message if the signed return address
  (VERP) proves which one that is, otherwise for the provider that other mail to the same
  domain went to.
- A record that arrives more than 14 days late is not counted.
- Only verified reports of the kinds abuse and fraud are complaints.
- Mail to your own inbound routes does not count, here or on the dashboard.
- Counts are kept for 400 days, also after retention has deleted the mail records. Each
  hour names its 100 largest domains and counts the rest together.

API: `GET /analytics/providers`, `/analytics/sources` and `/analytics/timeline` with
`dashboard:read`, `/analytics/reasons` with `mail:read`. Parameters: `period` (`24h`, `7d`,
`30d`, `90d`), `provider`, `source`.

## Allowed From domains (submission guardrail, spec 007)

A submission listener MAY carry an optional `allowed_from_domains` list. When it is
non-empty, the rendered policy adds a guard in `smtp_server_message_received`: an
**authenticated** session whose header `From:` domain (case-insensitive, exact — no
implicit subdomains) is not on the list is rejected with `550 5.7.1 sender domain not
permitted`. This is a typo/anti-spoofing guardrail — e.g. a sender authorized for
`example.com` who writes `From: no-reply@example.org` is refused so they fix it.

- Scope: submission listeners only, authenticated sessions only. Inbound-MX
  listeners, unauthenticated/trusted-relay traffic, and the null envelope sender
  (`<>` — bounces/DSNs) are never affected. A missing/unparseable `From:` on an
  opted-in authenticated submission fails closed (rejected).
- The guard is keyed on kumod's `received_via` (the listener's `bind:port`), so each
  submission listener enforces its own list.
- Byte-identical default: when no listener configures a list, **no guard Lua is
  emitted** and the policy renders exactly as before.
- Managed via the listener config (API `allowed_from_domains`, validated as
  well-formed domains at the boundary; UI field shown only for submission
  listeners). Reuses the existing listener read/write permissions.
