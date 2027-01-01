# Release notes

## Unreleased

- **Queues: move waiting mail to another group.** When a receiver defers mail from one group of addresses, open the queue and move what is waiting to another group, for one queue or for all domains of its provider at once. Iris refuses the move if KumoMTA could not use the target, counts afterwards whether every message arrived, and keeps a warning on the Queues page if not. Moves are in the audit log, Mail Logs and the message's timeline. Upgrade every node before using it. See [queue-move.md](queue-move.md).

- DMARC reports: the page now counts the reports together, as the Go version did. It shows the messages receivers reported and the share that passed DMARC, SPF and DKIM, what receivers did with the mail, messages per day, the largest sending addresses, and the numbers by domain and by reporter. Filters: domain, reporter and period. The list of reports shows each report's period and the policy the domain published. Reports received before this version have no period or policy stored: they count by the day they arrived, and the list shows a dash.

- VMTAs: the IP address must be one address. An address with a mask (`203.0.113.5/25`) or a port was saved as it was, and KumoMTA then refused every group that contains the VMTA: new mail for those groups was put off at submission with `421 4.3.0`, and waiting mail could not be moved to them. Saving such an address is now refused, and a VMTA that already has one blocks Apply config with a message that names it. After the upgrade, a blocked Apply means: correct the address of the named VMTA.

- Policy Simulator: with "Add Message-ID" switched on, every simulation ended as "Not known" (`msg:check_fix_conformance`). The simulator now follows that step and says when a Message-ID would be added. Real mail was not affected.

- Bounces, Classification rules and Suppression policy now share an SMTP response tester. Rule editors can preview an unsaved draft against recent replies, and suppression lookup shows recorded address and domain decisions. [Validation and rollback](../specs/046-explain-suppressions/quickstart.md#rollback)

- VMTAs & IPs keeps the selected VMTA across configuration, group membership, IP health and warm-up. Source details show routing dependencies, provider rates and matching message activity. Disabling a VMTA prompts for review of visible dependencies. Warm-up changes from either view reject stale schedules. [Validation and rollback](../specs/047-manage-sending-sources/quickstart.md#rollback)

- Sending IP detail shows the saved warm-up allowance, calculated refill and burst, and recorded connection limits. Cluster viewers can inspect node adoption and maintenance while the source stays selected. The view labels unavailable capacity explicitly. [Validation and rollback](../specs/048-inspect-sending-limits/quickstart.md#rollback)

- Routing rules, Blueprints and Shaping link to a delivery policy lookup that reuses the simulator. Inspect possible sending sources, fallback routing and missing headers, then compare TLS and other source changes across active, pending and retained configurations. Current observations are shown separately. [Validation and rollback](../specs/049-inspect-delivery-policy/quickstart.md#rollback)

## v0.24.0 — Admin navigation, Messages and Sending Domains

- Related admin pages now share sidebar destinations and tabs. Existing bookmarks and former page names still work.
- Message investigation links open the recorded configuration version and related records where the account has access. Returning from an incident restores the alert filters, page and keyboard focus.
- Message Search and Live events share recipient and time filters while keeping their own filters. Both open the same investigation and restore the originating list and keyboard focus. Unlinked events retain their SMTP response and raw record.
- Sending Domains now lists guided setups, DKIM keys and periodic health together. Resume an existing setup or keep the selected domain across health, manual DNS checks, signing keys, sending rules and DMARC reports. [Validation and rollback](../specs/045-manage-sending-domains/quickstart.md#rollback)

## v0.23.0: Inbound mail into Dovecot (LMTP)

- **Inbound → Routes has a new delivery, LMTP**, for a mailbox server such as Dovecot: give
  its host and port (`mail.internal:24`). See [inbound-lmtp.md](inbound-lmtp.md).
- **Each recipient gets its own result**, with the answer of the mailbox server in Mail Logs,
  Message Search and the investigation page. A full mailbox or a server that is down is
  tried again after a minute; nothing bounces while the server is only unreachable.
- **Test connection** on an LMTP route, and a Self Test check per route, tell whether the
  mailbox server answers.
- The connection is plain and without a login, for a trusted network. Dovecot gets the full
  address; for mailboxes named by the part before `@` set `auth_username_format = %n` there.
- Changed for all inbound routes: their mail counts as "Own routes" in the provider
  statistics, and a refused recipient of a route is no longer added to the suppression list.
- Needs KumoMTA 2025.01.23 or newer. Policy format 8 when an LMTP route exists: in a
  cluster, update all nodes before adding one. No migration.

## v0.22.0: Message investigation

- **One page per message** tells how it was submitted (SMTP login, listener, client address,
  time), how it was routed (rule, group, VMTA, sending IP, node, configuration version), how
  it was signed (DKIM domain and selector, return address) and every attempt to deliver it.
  Open it with "Investigate" in Message Search, or "Open the investigation" in the drawer of
  a message. See [message-investigation.md](message-investigation.md).
- **The page shows the past.** The facts are kept with the message when it is handled. A rule,
  group, VMTA or key that was renamed or deleted later is still shown, marked as gone, and
  nothing is filled in from today's configuration.
- **Message Search has more filters**: SMTP login, sending IP, VMTA, group, provider, cluster
  node, SMTP response code (`421` or `4xx`), number of attempts and configuration version. A
  filter alone is enough, and the search is part of the page address.
- **Switch it on** in Operations Console → Global Settings → "Record how messages were
  handled", then Apply config. KumoMTA restarts once. Off, the default, the policy is
  unchanged, and VMTA, node, provider, attempts and answers are shown as before.
- Not in this version: the name of the injection API credential (such mail shows the SMTP
  login Iris used), and grouping the messages of one submission.
- Migration 0047 (new columns on mail records and events; quick, no data is rewritten).
  Policy format 7 when the switch is on: in a cluster, update all nodes before switching.

## v0.21.0: DNS checks can ask public servers

- **Operations Console → Global Settings → DNS servers for checks** (for example
  `1.1.1.1, 8.8.8.8`): Self Test, Domain Health and Add Sending Domain ask these servers
  instead of the resolver of each node, so a local cache cannot show an old record. The
  setting is for the whole cluster and is followed within 10 seconds, without a restart.
  Empty, the default, keeps the resolver of the node.
- The Self Test page says where its DNS answers came from.
- Blocklist lookups keep using the node's resolver, because blocklists refuse questions
  from public resolvers.
- Migration 0046.

## v0.20.0: DMARC reports and complaints are read from mail

- **Deliverability → DMARC Reports fills by itself.** A DMARC aggregate report that arrives by
  mail on a bounce domain is unpacked (gzip, zip or plain XML) and stored. Until now such mail
  was filed as a bounce and the page stayed empty. Point `rua=` of your DMARC record at an
  address of a bounce domain.
- **Feedback-loop complaints** that arrive on a bounce domain are stored as complaints. One
  suppresses its recipient only when it carries a return address signed by Iris for a message
  in Mail Logs; any other is recorded as unverified.
- Nothing to configure in Iris and no Apply config. Mail that arrived earlier is not converted.
  See [DMARC reports and complaints by mail](dmarc-reports.md).
- A report attachment is unpacked only up to 20 MB, and a report cannot replace one of another
  sender or domain.
- Mail with bytes that are not UTF-8 no longer loses its content on the way to the bounce
  worker.

## v0.19.0: a wizard for adding a sending domain

- **Deliverability → Add Sending Domain**: twelve guided steps from a new domain to mail that
  is signed, routed and delivered. Iris generates the DKIM key, shows the DNS records to
  publish and checks them, makes the routing rule, simulates a message, sends a real test and
  reads its fate from the mail log. Every state is checked live, and you can leave and come
  back. See [Adding a sending domain](domain-onboarding.md).
- **Nothing is live before Activate.** Until then only the wizard's own test message takes the
  new route. Activation is refused while a required step is open.
- **Routing rules can match the From domain** of a message (Outbound → Routing Rules, match
  *From domain*). The wizard's rule is such a rule and can be changed there like any other.
- In a cluster, update all nodes before you use either: a configuration with a From-domain
  rule or a domain in setup is format 6, which an older node refuses. A configuration without
  them is rendered exactly as before.
- Migration 0045 adds two tables and one column. API: new `/onboardings`.

## v0.18.0: suppression by cause, and a retry time

- **Iris recognises why a delivery failed** (domain does not exist, mailbox does not exist,
  mailbox full, mailbox disabled, refused as spam, our IP blocked, temporary) and **each cause
  has its own policy** on the new page Monitoring → Suppression Causes: on, watch only or off,
  after how many failures within which time, and for how long, in up to three steps that grow.
  See [Suppression by cause](suppression-causes.md).
- **Mail for a domain that does not exist is refused when it is submitted**, and a domain that
  stops existing is suppressed as a whole for 30 days. A name service that fails refuses nothing.
- **Failed attempts count**, not only final bounces: a mailbox that is full three times within
  three days can be suppressed after hours, not after the message expired. This policy starts
  on *watch*: the page shows what it would suppress until you switch it on.
- **Mail that waits for a recipient who is suppressed meanwhile is ended** at its next failed
  attempt and logged as a bounce, and no longer retried for days.
- **Retry mail for**, a new setting under Operations Console → Global Settings: how long a
  message that is put off is tried again, from 10 minutes to 30 days. Empty keeps KumoMTA's 7 days.
- Mail Logs, Message Search and Suppressions show the cause; Mail Logs can filter by it. A
  bounce rule can give an answer a cause (*Take it for a cause*).
- **After the upgrade, use Apply config once**: the configuration shows as changed, because
  KumoMTA now reports failed attempts and does the refusing and ending. In a cluster, update all
  nodes first: an older node refuses the configuration. Until then everything works as before.
- What bounced finally before still suppresses as before: mailboxes that do not exist or are
  disabled at once, for the duration in Global settings. If *Auto-suppress hard bounces* was off,
  these policies start as off. Your bounce rules are kept.
- Migration 0044 adds four tables and four columns. API: new `/suppression-causes`.

## v0.17.0: a Message-ID for mail that has none

- **Iris can add a `Message-ID` to mail that comes without one**, as monitoring systems often send
  it. Spam filters count a missing one against the mail. Switch it on under Operations Console → Global Settings →
  *Add a Message-ID to mail that has none*, then use Apply config. Mail that has one is not changed.
- It is off by default. In a cluster, update all nodes first: an older node refuses the
  configuration instead of leaving the header out.
- Migration 0043 adds one column.
- **Mail Logs also lists the attempts that the other server put off** (*TransientFailure*), with
  its answer, so mail that is still waiting can be found without knowing an address. Until now
  the filter offered that type but never found anything. Attempts are there only while *Record
  message details* is on. Arrivals (*Reception*) are listed when the filter asks for them.

## v0.16.0: mail over HTTP, compatible with GreenArrow

- **`/api/v1/send.json` works like GreenArrow's HTTP Submission API**: single mails or up to 500 in
  one request, attachments, mailclass, and an `idempotence_key` that prevents sending twice, on all
  nodes together. Templates (`individualize_messages`) are not supported.
- **Clients of the Go version work again**: `/api/inject` takes the same request and gives the same
  answers. The guide had wrongly said this of `/api/v1/inject`.
- **Injection can have a port of its own**, away from the admin API: `IRIS_INJECTION_HTTP_ADDR=:8025`.
  Nothing changes without it.
- See [Mail over HTTP](greenarrow-injection.md).

## v0.15.0: Valkey balances itself

- **Iris balances the Valkey cluster by itself.** After a node was away, another one holds two of the
  three main instances. About a minute after the node is back, Iris gives it one again. Running
  `valkey-cli cluster failover` is no longer needed.
- **Cluster Health shows the database servers and the members of the Valkey cluster**, and whether
  they would survive the loss of a node. Self Test checks Valkey too.
- API: new `GET /cluster/valkey`.
- `iris database status` no longer advises `promote` while Iris moves the database by itself.
- New guides: [from one database to three](upgrade-three-databases.md) and
  [from one Valkey to a cluster](valkey-cluster.md). The guide for a single node no longer loses
  entries of Mail Logs when Valkey changes.

## v0.14.0: the database switches by itself

- **With PostgreSQL on all three nodes, Iris moves the database by itself if the primary is lost**,
  usually within 25 to 50 seconds, and repairs the old server when it comes back. Nothing that Iris
  has confirmed is lost. It is off until `sudo iris database auto on`. See
  [The automatic switch](standby-database.md#the-automatic-switch-with-three-servers).
- The leader role of Iris moves to the node with the primary.
- `iris database switchover` and `promote` work with three servers. New: `auto on` and `auto off`.
- The dashboard and Self Test show whether Iris could switch now. The alert *Database moved* is on
  by default.
- Nothing changes with one or two database servers.
- **Once the automatic switch was on, an older version cannot start on these nodes.**
- API: `/cluster/database` also gives `auto`.
- The nodes of a cluster also sign their answers in the election of the leader now.
- Migration 0042 adds two small tables.

## v0.13.0: a standby copy of the database

- **A second node can keep a copy of the database, and one command makes it the primary**, without
  another service. New: `iris database prepare`, `standby`, `status`, `promote`, `rejoin` and
  `switchover`. See [A standby copy of the database](standby-database.md).
- **Iris finds the primary by itself** if `IRIS_DATABASE_HOSTS` names both servers. An old primary
  that comes back is ignored, also by a node that was off during the switch.
- The dashboard and Self Test warn if the standby is missing or behind.
- [From one node to a standby database](upgrade-single-node.md) leads through the upgrade of an
  installation with one node.
- Nothing changes with one server. Update all nodes before you set `IRIS_DATABASE_HOSTS`.
- API: `/cluster/database`.

## v0.12.1

- `/api/v1/cluster/leader-health` answers `YES` on the leader and `NO` on every other node, as
  plain text. The status codes stay: 200 and 503.

## v0.12.0: names of routing rules

- **Routing rules have a name**, and **Mail Logs show which rule a message matched**, in the list,
  in the details and in the history of a message. *No rule matched* is mail that used the default
  route. Mail Logs can be filtered by both, under *More filters*.
- **The dashboard shows how much mail each rule handled**, and how much of it was delivered, bounced
  and deferred, for the chosen time. A click leads to that mail.
- Existing rules get a name from what they match, such as `gmail.com to pool-a`, until you give them
  one. API clients that do not send `name` keep working.
- **Use Apply config once after all nodes are updated.** KumoMTA restarts by itself then, one node at
  a time, because it reads the fields of its log records only when it starts. Mail received before
  has no rule.
- Records keep the name that the rule had then, so the numbers of a renamed rule start again.
- API: `rule` and `no_rule` for `/mail-records`, and `/analytics/routing-rules?hours=24`.
- Migration 0041 adds a column to three tables, an index, and a table for the hourly numbers.

## v0.11.0: shared sending limits

- **One switch for sending limits that all nodes share**, under **Operations → Operations Console**,
  instead of `throughput.cluster_throttles` in the file of every node, which keeps working. One
  node alone can then send the whole number of a warm-up day, as soon as all nodes follow.
  KumoMTA restarts by itself after Apply config, one node at a time. Where Iris cannot restart
  it (see Self Test), do that yourself, because until then this node counts for itself.
- **With `cluster_throttles`, mail no longer waits while Redis is down**, except that of a warm-up.
  KumoMTA counted its connections in Redis too. It still does if you set
  `max_connections_per_source`. If you use `cluster_throttles` already, use Apply config once.
- Starting a warm-up warns if each node may send only its part of the number.
- **Reload works without a hook**: *KumoMTA Config → Reload* failed with "no reload hook is
  configured". Without one, Iris now asks KumoMTA itself.
- Without a Redis address, nodes cannot count together. A warm-up then divides its numbers even if
  `cluster_throttles` is on; before, every node could send the whole number.
- Migration 0040 adds a column to the global settings.

## v0.10.0: default route

- **A default route for mail that no routing rule matches**: choose a VMTA group or a VMTA under
  **Routing Rules**. Before, such mail always left from the address and with the name of the
  machine. Until one is chosen that stays so, and **Self Test** warns about it.
- **A disabled VMTA no longer gets a share of its group.** Its share left from the address of
  the machine. Only if you have such a group, the generated policy changes. If **all** VMTAs of
  a group are disabled, mail that a routing rule sends there now waits, as for a disabled group.
- **In a cluster, update all nodes before you choose one.** A node with an earlier version
  keeps its configuration until it is updated.
- Migration 0039 adds two columns to the global settings.

## v0.9.0: signed return addresses for the whole cluster

- **Signed return addresses (VERP) are turned on in the UI**, once for all nodes:
  **Operations → Global Settings**. Enter a bounce domain such as `bounce.{domain}`, which gives
  each sending domain its own, and turn on **Signed return addresses**. Iris makes the secret
  itself and hands it to every node; no file or service has to be changed.
- The page lists the MX and SPF records that are needed, and **Self Test** checks them and
  whether a listener takes mail on port 25.
- Without it nothing changes: the generated policy stays the same, and `verp` in the
  configuration file works as before. Turning it on restarts KumoMTA once.
- **In a cluster, update all nodes before you turn it on.** A node with an earlier version
  keeps its configuration until it is updated.
- Migration 0038 adds a setting and the table `return_address_secret`.

## v0.8.0: API keys

- **API keys** let scripts use Iris as you: **Access & Security → API Keys**. A key has the
  permissions that its user has at that moment. See [authorization.md](./authorization.md).
- **Security: MFA could be avoided with the password alone.** A login that still waited for its
  code was accepted by some endpoints, also by the one that enrolls MFA anew. Look for
  `auth.mfa.confirm` in the audit log that the user did not do.
- Migration 0037 adds the table `api_keys`.

## v0.7.2: DKIM by sender, Mail Logs, routing rules to a single VMTA

- **Mail is signed only with the DKIM key of its From domain**, or of the nearest parent
  domain that has one. Before, every message got a signature of every domain. Mail from a
  domain without a key is not signed.
- **Mail Logs are filled without extra settings.** Without `kumomta.log_hook_url`, KumoMTA
  writes its results to the Redis stream that Iris reads; before, they went nowhere.
  `kumomta.log_transport: "off"` turns this off. **The next Apply restarts KumoMTA once.**
- With traffic shaping automation, a VMTA is announced with its EHLO domain and no longer with
  the name of the machine.

- **A routing rule can send through a single VMTA**, not only through a VMTA group. The form
  offers both to choose from; before, it was a text field.
- A rule that is on needs a target that exists. Before, mail for a wrong name stayed in the
  queue. **Rules made earlier are not checked:** open those with a target "(not found)".
- A rule that already names a VMTA sends through it from the next Apply. Otherwise the
  generated policy does not change. No migration.

## v0.7.1: nodes from the Proxmox installer

- `iris kumomta install` works on nodes from the Proxmox installer. It refused their
  `kumomta.config_path`, `/var/lib/iris/iris_generated.lua`; now it uses
  `/opt/kumomta/etc/policy/iris_generated.lua` instead. No file has to be edited.
- The Proxmox installer sets the right path, and its firewall lets the other nodes reach
  kumo-proxy (port 5000). **Nodes that exist already need that rule by hand:** see
  [cluster-egress-kumo-proxy.md](./cluster-egress-kumo-proxy.md). `iris proxy install` also
  shows what to add to nftables.
- If Iris may not write DKIM keys or passwords, the message names the folder and the command
  that helps, instead of "create key dir: Read-only file system".
- No migration. The generated policy does not change.

## v0.7.0: KumoMTA and rspamd on every node (spec 022)

- **Run `sudo iris kumomta install` on every node, one after the other**, unless you have
  connected KumoMTA with Iris yourself. A packaged KumoMTA loads its own policy, not that of
  Iris, and Iris could neither write the policy nor restart KumoMTA; until now nothing said
  so. The command sets this up, and `--dry-run` shows it first. Then apply the configuration.
  See [kumomta-config.md](./kumomta-config.md#how-kumomta-gets-the-configuration).
- **From the first Apply after that, KumoMTA runs what you have configured in Iris.** Check
  the preview before: listeners, relay addresses and routes of the old policy no longer count.
- **The dashboard shows KumoMTA, rspamd and kumo-proxy of every node**, with the reason and
  what to do. Self Test checks KumoMTA and rspamd too, so it may show new problems.
- Changed SMTP AUTH passwords and webhook secrets take effect with Apply, which restarts
  KumoMTA for them. Before, it kept the old ones until somebody restarted it.
- DKIM and TLS keys, and files with passwords, are written as `0640` if their folder shares its group (setgid), because
  KumoMTA runs as another user. Otherwise they stay `0600`.
- Update all nodes. Migration 0036 adds a table. The generated policy does not change.

## v0.6.0: routes between nodes, and DKIM import (spec 021)

- **You may get an alert after the update.** In a cluster, nodes send from the addresses of
  other nodes through kumo-proxy. Iris generated these routes, but never noticed if the proxy
  was missing; such mail failed. Every node now checks its routes each minute. The result is
  on **Cluster Health** and in **Self Test**, **Apply** asks first if a route fails, and the
  alert *Proxy route failing* is on by default. A single node without proxies sees no change.
- **`sudo iris proxy install`** sets up kumo-proxy on a node as a service, checks it and
  registers it in the cluster. Run it on every node that owns a sending address, and let only
  the other nodes reach its port. A proxy that you set up by hand is left alone. See
  [cluster-egress-kumo-proxy.md](./cluster-egress-kumo-proxy.md).
- **DKIM keys can be imported**, for a new domain and when replacing a key: RSA, 1024 to 4096
  bits, PEM without a passphrase. See [per-domain.md](./per-domain.md#importing-a-dkim-key).
- Update all nodes. The routes of a node with an earlier version are shown as unknown. The
  generated policy does not change, so there is nothing to apply. Migration 0035 adds a table.

## v0.5.0: admin changes (spec 020)

- Admin lists now search all matching records and show filtered totals. Searches
  treat `%` and `_` literally. Audit details and raw messages stay outside search.
- Users can change their own passwords. Administrators can replace roles, reset
  passwords and rotate mailbox and injection credentials. Check the
  [authorization guide](authorization.md#admin-permissions) for validation and grants.
- **Security: only owners manage owners.** Before, everyone with `user:write`, such as a
  `security_admin`, could make themselves owner or reset the password of an owner. Check
  under Security → Users that only the right people are owners.
- Seeding blueprints, changing DKIM signing and removing inbound routes update
  stored configuration. Review the preview and apply separately. Event processor
  tests report unavailability while the integration is disabled.
- Probe details show escaped content and event history. DMARC reports include
  source records and global domain counts. Monitor thresholds must be a JSON
  object. Saving settings and sending a test to enabled channels are separate actions.
- Live mail requires `mail:read`. It refreshes the current page on reconnect.
  Manual filtering remains available if live access fails.

Deploy the API first and then the UI. Check existing monitor thresholds for
non-object values and update clients that send null or blank credentials.
No schema migration is required. To roll back, restore the previous UI first.
Before reverting the API, block `/api/v1/events/stream` at the proxy or restrict
it to mail readers because the older API accepted any session. Rolling back
binaries leaves saved settings, role changes and rotated credentials in place.

## v0.5.0: policy simulator (spec 019)

- **Tools → Policy Simulator** shows what KumoMTA would do with a message, and why: accepted
  or refused, inbound route, queue, VMTA group and addresses. It runs the generated policy
  itself, and compares the active configuration with the one that is not applied yet. Nothing
  is sent. See [kumomta-config.md](./kumomta-config.md#policy-simulator).
- **Messages can be saved as tests.** **KumoMTA Config** runs them, lists those with another
  result than expected, and asks before it applies such a configuration.
- **Forwarded mail uses the VMTA group of its routing rule.** Rules had no effect on inbound
  routes of the type "forward". If a rule matches such mail, check that the addresses of its
  group can reach the destination. The queue is then named `group@iris_route_N` instead of
  `iris_route_N`: suspend it again under the new name if it was suspended.
- The generated policy looks a little different, so the configuration is shown as not applied
  after the update, without a changed entry. Apply it once.

## v0.5.0: IP reputation and warm-up (spec 016)

**What changes for existing installations**

- **Warm-up schedules now have an effect.** Until now they were stored but never limited
  anything. Existing ones become drafts without a plan, so nothing changes until you give them
  a plan and start them.
- **Update all nodes before you start a warm-up.** Earlier versions do not know the limit.
- The API of warm-ups changed: `plan` replaces `curve`, `ip` is that of the VMTA, and `status`
  is changed with `POST /warmup-schedules/{id}/start`, `/pause` and `/resume`.

- **KumoMTA goes on taking mail when Redis is away.** The lookup of suppressed recipients was
  meant to let mail through then, but waited for minutes, and no mail was accepted. It gives up
  after 2 seconds now. Mail to suppressed recipients is not refused during that time.
  Apply the configuration once after the update.

- **Inbound routes take mail from outside.** Before, KumoMTA answered "relaying not permitted"
  to everyone who was not in the relay hosts of the listener. **If you set the relay hosts of
  a public listener to `0.0.0.0/0` because of that, remove it: it makes the server an open
  relay.** A domain that has routes for single addresses only refuses its other addresses.
  Listeners that need a login take no mail without one.
- **Inbound routes of the type "forward" forward.** Before, they had no effect. The
  destination is `host` or `host:port`.
- **Suppressions, inbound routes and routing rules ignore upper and lower case** of the
  recipient. Before, `User@example.com` was sent although `user@example.com` was suppressed.
- **Traffic shaping automation with a TSA address** no longer keeps KumoMTA from starting.

**What is new**

- **Sending → IP Warmup** limits a new address to a number of messages per day that grows, and
  pauses when receivers object. See [kumomta-config.md](./kumomta-config.md#warm-up-of-a-new-address).
- **Sending → Sending IPs** shows the state of every address with the reasons: rates of the last
  24 hours, blocklists, reverse DNS and warm-up, and the numbers per mailbox provider.
- A new alert rule reports a warm-up that Iris paused.

## v0.5.0: alerting and incidents (spec 015)

- **Iris notices problems by itself**: stalled workers, silent nodes, nodes with another
  configuration, stopped deployments, large and old queues, high bounce, deferral and
  complaint rates, certificates that expire, failing domains, blocklisted addresses and
  unusually many suppressions. See [configuration.md](./configuration.md#alerts).
- **Choose channels in Monitoring → Alert Rules.** Until then incidents are only recorded.
- Incidents can be acknowledged, commented and silenced, and show what was changed before
  they started. The number of open ones is in the header.
- The addresses of enabled VMTAs are now checked on the configured blocklists every 4 hours.
- Webhooks of alerts have an additional field `incident`. Repeated attempts keep their `id`.
- New permissions `alerts:read` (all built-in roles) and `alerts:write` (owner and operator).

## v0.5.0: domain health and suppression center (spec 018)

**What changes for existing installations**

- **Your bounce rules now take effect.** Until now they were stored but never used. Look
  through **Monitoring → Bounce Rules** before you upgrade. The three built-in rules are
  removed; without own rules Iris decides as before. The action `retry` is now *Count as an
  unclear failure*, and `POST /bounce-rules/reset` is gone.
- **Self Test** checks DMARC as well and evaluates SPF as receivers do, including `include`,
  `redirect`, `a`, `mx` and the limit of 10 lookups. Missing DNS records are now reported as
  missing; before, they were shown as "unknown". Expect new warnings.
- New DKIM selectors must be valid DNS names.

**What is new**

- **Deliverability → Suppressions** explains why an address is suppressed, filters the list,
  and imports and exports CSV files.
- **Deliverability → Domain Health** checks DKIM, SPF, DMARC and MX of every sending domain
  at least every 6 hours, shows the record to publish, and keeps a history of changes.
- **DKIM keys can be replaced without a gap** on the same page; see
  [Per-domain settings](per-domain.md#replacing-a-dkim-key).
- Creating, switching and replacing DKIM keys, suppressions and bounce rules are in the audit log.

## v0.5.0: maintenance and applying node by node (spec 017)

- **Operations → Cluster Health → Start maintenance** takes a node out of service: it
  refuses new mail with a temporary error, sends what it has, and the page says when it
  is empty. See [deploy-bare-metal-cluster.md](./deploy-bare-metal-cluster.md#11-day-2-operations).
- **KumoMTA Config can install a configuration on one node after the other.** The next
  node follows when KumoMTA on the one before answered for 30 seconds. It stops at the
  first problem, and the other nodes keep what they have. The usual Apply works as before.
- **`GET /health/traffic`** tells a load balancer for SMTP whether a node takes mail.
- A node that has another configuration than the published one was shown as `in_sync` on
  Cluster Health if the leader had not changed. It is now `catching_up`.
- Update all nodes before you use either: earlier versions ignore both.

## v0.5.0: queue management (spec 014)

- **Operations → Queues** shows what is waiting on all nodes, how it changed in the last
  hour, the oldest message, the next attempt and why mail is waiting. Queues can be
  suspended, retried or bounced there, on all nodes or one. See
  [kumomta-config.md](./kumomta-config.md#queues). The console links to it.
- **Suspended queues started again by themselves after 5 minutes.** They now stay
  suspended until you resume them or for the time you choose, also after a restart of
  KumoMTA.
- **Bouncing a queue went on for 5 minutes** and also bounced mail that arrived in that
  time. It now bounces only what is waiting.
- **An action on the queue of a domain without a pool also hit the queues of all pools
  for that domain.** It is now for the shown queue only.
- Every action on a queue is in the audit log, with the result of each node.
- `GET /queues` lists all nodes from the database, in pages. `name` and `messages` are as
  before; `status` can now also be `partly_suspended`. The total is in `meta.messages`.
- In a cluster, nodes that are not updated yet are missing on the page and do not follow
  actions.

## v0.5.0: provider analytics (spec 013)

- **Overview → Providers** shows delivery, bounce, deferral and complaint rates per
  mailbox provider and sending VMTA for up to 90 days, their course, and the most
  frequent answers. Company domains count for the provider that hosts them. See
  [kumomta-config.md](./kumomta-config.md#provider-statistics).
- **The bounce total on the dashboard was always 0.** It counted a table that nothing
  fills. It now counts bounced messages.
- **Dashboard totals now cover 400 days** instead of all mail that is still in the
  database, and stay when retention deletes mail records. They update once a minute.
  Mail to your own inbound routes no longer counts in them.
- The delivery rate on the dashboard is now delivered / (delivered + bounced + expired).
  Failed attempts that are retried no longer lower it.
- After the upgrade, Iris counts existing mail in the background, newest first. Mail
  recorded before has no provider, so it is assigned by domain: company domains hosted at
  Google or Microsoft count as "Other". 20 million records took 2.5 minutes.

## v0.5.0: message timeline (spec 012)

- **Monitoring → Message Search** finds a message by recipient, sender or id and shows
  what happened to it. The details in Mail Logs show the same.
- **Record message details** in Global Settings also records receptions and every failed
  attempt. It is off by default and needs space; the page shows how much. In a cluster,
  update all nodes before you turn it on. See
  [kumomta-config.md](./kumomta-config.md#message-details).
- With signed return addresses (VERP), mail logs now name the original sender instead of
  the return address. This starts with the next Apply config, which restarts KumoMTA.
- "Retry now" in KumoMTA no longer hides the later result of a message.
- **The upgrade builds two indexes** on the mail log. This took about 1 minute per 10
  million records on a desktop computer. New records wait in Redis meanwhile.

## v0.5.0: configuration history (spec 011)

- **Apply refuses what you have not seen.** If the configuration changed since you
  opened the page, nothing is applied and the page shows the new changes. Scripts that
  call `POST /kumo-config/apply` without a body work as before; send
  `expected_revision` to get the same protection.
- **KumoMTA Config shows what changes** since the active version and, in a cluster,
  which nodes change and which need a restart.
- **Sending → Config History** lists applied versions, compares any two and restores an
  older one. See [kumomta-config.md](./kumomta-config.md#history-comparison-and-restore).
- History starts with the first version that is applied after the upgrade. A cluster
  also gets its active configuration as the first version.
- Passwords in the addresses of Redis and webhooks are masked in saved versions.
- **Security fix.** Text that users enter could become code in the generated policy: with
  `webhook:write`, a crafted webhook address ran as Lua in KumoMTA after the next Apply.
  All values are now escaped. Released versions up to 0.4.1 are affected. If people you
  do not fully trust have had `webhook:write`, `vmta:write`, `routing:write` or
  `dkim:write`, look through those entries for unexpected quotes.
- **Bare-metal installations:** remove `IRIS_KUMOMTA_RELOAD_COMMAND` if it is
  `systemctl reload kumomta`. It never worked, and Apply reports it as an error.

## v0.5.0: live integrations (spec 010)

Read this before upgrading: several functions reported success without doing
anything. They now work, or say why not.

**API changes**

- **`POST /inject` really sends.** It used to answer `202` and drop the message. Now
  `202` means that KumoMTA has taken it. Clients must handle `503` (try again) and
  `422` (refused; names the recipients). It needs an enabled submission listener on the
  node, or `injection.smtp_addr`, for example if KumoMTA runs in another container.
  See [configuration.md](./configuration.md#injecting-mail-post-apiv1inject).
- **`POST /service-control` acts on KumoMTA** and reports the result and the node.
  Without a configured reload or restart command it answers `409` instead of success.
- Functions of an integration that is not set up answer `409` with the reason.
- `POST /system-monitor/test` sends to all notification channels. `notify_email` in
  `/system-monitor` was never used and still is not: add a channel instead.

**Allowed From domains**

A listener bound to `0.0.0.0` ignored its *Allowed From domains*. They are now enforced
after the next Apply config. **Check the lists before you apply**: mail from other
domains that got through until now is then refused.

**New**

- TLS certificates from Let's Encrypt through Cloudflare DNS, installed on every node
  and renewed. See [certificates.md](./certificates.md). Requests made before the
  upgrade were never real; they are marked as simulated. Use **Try now** on them.
- Inbox accounts and probes use real IMAP and POP3 mailboxes.
- Notifications by email and signed webhook, for now only tests.
- Blocklist checks ask real lists and tell *not listed* from *unknown*.
- Every page of an integration shows whether it is live, simulated or disabled.

**Retention**

Policies were saved but never carried out. After the upgrade, **nothing is deleted
until an administrator allows it once** under Operations → Retention. Check the
policies first. The audit log is kept for at least 90 days whatever its policy says.
The first run can take long, because it compresses all old data.

## v0.5.0: runtime reliability (spec 009)

Read this before upgrading: some settings that were stored but ignored now work.

**What changes for suppressions**

- **Fewer bounces suppress.** Only a failure that is the recipient's own fault
  (no such mailbox or domain, mailbox disabled) suppresses at once. Blocks for
  spam or reputation no longer do: they say something about the sender.
- **Automatic suppressions now expire** after *Suppression duration* in Global
  settings, 30 days by default. Set it to 0 to keep them for ever. Suppressions
  that exist already keep their expiry.
- **Soft bounces count.** An address is suppressed after *Soft-bounce threshold*
  messages (5 by default) that finally failed for an unclear reason, such as a
  full mailbox, with no delivery in between. Set it to 0 to turn this off.
- **Complaints need a verified feedback loop** while *FBL requires verification*
  is on, which is the default. Before, a complaint for a domain without a loop
  suppressed as well. Check **Feedback Loops** and use **Verify** on the loops you
  trust, or turn the setting off. Complaints are recorded either way.
- **Forged bounces no longer suppress.** Anyone who had received a mail could make up
  a bounce that suppressed any address. Now only the recipient of the original
  message, as recorded in Mail Logs, is suppressed. A bounce whose message is no
  longer there has no effect, so keep mail records for at least a week.
- **Bounce messages need `IRIS_VERP_SECRET`** in the environment of Iris and of
  KumoMTA, with the same value. Without it they are recorded but suppress nobody.
  Rejections during delivery are not affected, nor is `POST /dsn-messages/ingest`,
  whose callers need the `suppression:write` permission.
  In a cluster, set it on every node: they share the work. Until all nodes run this
  version, the old ones still accept forged bounces.
- A bounce to a malformed return address could crash the bounce worker over and
  over. It is now just recorded.
- Suppressions that existed only in Redis are imported and become visible on the
  Suppressions page.

**Bounce domain**

The *Bounce domain* in Global settings is now used, if signed return addresses
(VERP) are enabled, from the next Apply config on. It takes precedence over
`verp.default_bounce_domain`. **Check the stored value before you apply:** its DNS
must point to this system, or bounces are lost, and it must be used for nothing
else, because all mail to it is treated as bounces. Clear it to keep the domain from
the configuration file. Bounces to the configured domain are still accepted;
those to a previously *saved* domain are not.

**Operations**

- Iris starts without Redis and recovers by itself when Redis or Postgres return.
- **Workers** replaces Worker Errors and shows every node. The Dashboard warns when
  processing has a problem. See [clustering.md](./clustering.md#operator-visibility)
  for the metrics.
- Changes of the global settings are validated and audited.
- `database.max_conns` must be at least 2 (default 10).
- Upgrade all nodes of a cluster together where possible: nodes on the old version
  keep suppressing by the old rules.
