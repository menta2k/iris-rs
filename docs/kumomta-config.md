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

## How KumoMTA gets the configuration

KumoMTA comes with a policy of its own, `/opt/kumomta/etc/policy/init.lua`, and its service
loads only that. Iris writes another file, `kumomta.config_path` (by default
`/opt/kumomta/etc/policy/iris_generated.lua`). **After a plain installation nothing connects
the two**: Iris may not write there or restart KumoMTA, and KumoMTA keeps running its own
policy. On each node, once KumoMTA and Iris are installed:

```sh
sudo iris kumomta install --dry-run   # shows everything that it would change
sudo iris kumomta install
sudo iris kumomta status
```

Then apply the configuration in Iris. The command

- makes `init.lua` load the generated policy. The present one is kept as
  `init.lua.before-iris` and works until the first Apply. If you have changed it, enter what
  you need of it in Iris, then add `--replace`;
- lets Iris write below `/opt/kumomta/etc/policy`, `dkim` and `tls`, and KumoMTA read the keys
  there (`0640`, group `kumod`; elsewhere keys stay `0600`);
- lets Iris **restart KumoMTA**, and nothing else: whoever may open
  `/run/iris-kumomta-restart.sock` (root and the group `iris`) causes a restart. Iris needs no
  root, `sudo` or polkit rule for it. This is used before `restart_command`, which with
  `systemctl` fails for the user `iris`; a `restart_url` still comes first;
- lets KumoMTA read the passwords for SMTP AUTH and webhooks, which are not part of the policy,
  from `/opt/kumomta/etc/iris-secrets`;
- turns the stub mode off, then restarts KumoMTA and Iris. In a cluster, do one node after the
  other.

It can run again at any time. `sudo iris kumomta uninstall` restores what was there before.
Connections that you made yourself, with `dofile` in `init.lua` or `--policy` in the service,
are recognised and stay. Then hand the passwords over yourself: `smtp_auth_env_path` and
`webhook_secret_env_path` name the files, for an `EnvironmentFile=` of `kumomta.service`. Do
that only if this service has `User=kumod`, because the user `iris` can write the files.

**Dashboard → Services** and **Tools → Self Test** show for every node whether KumoMTA is
installed, runs and loads the policy of Iris, whether Iris can restart it, and whether rspamd
answers; the dashboard also shows kumo-proxy. The nodes report every 10 seconds.
API: `GET /cluster/services` with `cluster:read`.

With containers, share a volume and set `restart_url` or `restart_command` instead. Iris does
not see the process of another container, so it does not check which policy it loads.

## Reload vs restart

The init block holds listeners + process-level setup that kumod only re-reads on
restart. Everything else (queues, egress, DKIM signing, TLS policy) is
reload-safe. The dual checksum distinguishes the two automatically.

KumoMTA reads the passwords for SMTP AUTH and webhook secrets once. After you
changed one, Apply restarts it, also if nothing else needs a restart.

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

## Warm-up of a new address

A new address that sends a lot at once is often refused. **Sending → IP Warmup** gives a VMTA
a number of messages for each day (1 to 90 days, never falling); *Propose* makes such a plan.

- **Start it, then apply the configuration.** The first day begins once it is applied. The
  following days need no Apply: Iris writes the number of the day to Redis every minute, and
  KumoMTA reads it within another minute.
- The VMTA takes no more than this number in 24 hours, over all destinations. Most of it is
  spread over the day; 1/24 can be sent at once. **The rest goes through the other VMTAs of the
  group.** If the group has none that is not being warmed up, the rest waits.
- **Iris pauses** a warm-up and goes back one day if a blocklist has the address, or if in the
  last 24 hours too much mail bounced (5%), was deferred (20%) or was complained about (0.1%).
  The limits can be changed. Rates of fewer than 100 messages are not used, and neither is a
  single complaint. Deferrals are only known with [message details](#message-details).
- A paused warm-up keeps the number of its day. A person resumes it, or Iris does after 48 good
  hours if this was chosen. After a person resumed it, earlier problems do not count again.
- After the last day there is no limit any more. It may stay in the policy until the next Apply.
- **In a cluster**, every node gets the same part of the number. If one node sends most of the
  mail of this VMTA, less is sent in total. With **Share sending limits between all nodes**
  (Operations Console), the nodes count together, and each can use the whole number.
- If the VMTA gets **another address**, the warm-up begins again with day 1 for it.
- In a group of `throughput.pinned_pools`, mail over the number leaves its pinned VMTA for
  another one of the group.
- Statistics belong to the name of a VMTA. After renaming one, its earlier mail does not count.
- If Redis does not answer, KumoMTA keeps the last number. If it restarts meanwhile, it uses the
  number of the first day, on every node.
- **Traffic shaping automation** decides about limits itself, so a warm-up cannot be started
  while it is on, and has no effect if it is turned on later.

**Sending → Sending IPs** shows for each VMTA how receivers take its mail, the blocklists that
have it, and whether its reverse DNS leads back to it. Lists and DNS are asked every 4 hours.

## Policy simulator

**Tools → Policy Simulator** answers what KumoMTA would do with a message. You describe it:
recipient, sender, headers, listener, client address, login and what the spam scan says. Iris
runs the generated policy itself for it, and says step by step why.

- Choose the **active** configuration, the one **not applied yet** or an earlier version, and
  compare two of them. In a cluster, choose the node.
- **Nothing is sent or written.** The policy runs without files, network and commands, for at
  most 2 seconds and with at most 64 MB.
- Real data is used for suppressions and the present numbers of warm-ups. Those who may not see
  suppressions (`suppression:read`) are told that they were not checked, and those who may not
  see inbound routes (`webhook:read`) do not see where these lead. Whether an SMTP user exists
  can be found out with `routing:read`.
- A cluster node that still uses an earlier configuration is simulated with that one.
- Assumed: the password of the login is right, the scanner says what you chose, and no limit is
  reached yet. DNS is not asked, so the receiving server is not shown. Traffic shaping
  automation is not simulated; the result says so if it is on.
- If the policy uses something that the simulator does not know, the result is "Not known"
  with its name.

**Saved tests.** Save a message with the result you expect, up to 200. **KumoMTA Config** runs
them for what is not applied yet, lists those that give another result, and asks before Apply.
Only the page does this: Apply through the API does not run them.

API: `POST /simulator/run`, `/simulator/tests` and `/simulator/tests/run`, with `routing:read`,
and `routing:write` to change tests.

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
