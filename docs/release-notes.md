# Release notes

## Unreleased: runtime reliability (spec 009)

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
