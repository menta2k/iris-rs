# Message investigation

One page tells what happened to one message, from the moment it was handed in to its last
attempt, with the facts as they were at that moment.

## Switching it on

**Operations Console → Global Settings → Record how messages were handled**, then **Apply
config**. KumoMTA restarts once for this, because the fields of its log records are set at
start. In a cluster, update every node first.

Off, which is the default after an upgrade, the generated policy is exactly what it was.
Messages from before the switch are never filled in from today's configuration: their page
says "Not recorded for this message". A message that was accepted before the switch and
delivered after it shows its listener and login, but not its group or signature.

Nothing extra is written per message. The facts travel in the log records that Iris stores
anyway, as a few more columns.

## The page

Open it from **Monitoring → Message Search** ("Investigate" on a row) or from the drawer of a
message in Mail Logs or Message Search ("Open the investigation"). Its address can be shared.

1. **Submission**: the SMTP login, the listener the message came in on, the address of the
   client, and when it was submitted.
2. **Routing**: the routing rule that matched, the group and the VMTA that were chosen, the IP
   address it was sent from, the node, and the configuration version.
3. **Authentication**: the domain and selector of the DKIM signature, or that the message was
   not signed, and the return address.
4. **Delivery**: every attempt in order, with the other server, the sending IP, the answer with
   its code, the cause Iris recognised, and the result.

A name that the configuration no longer has is still shown, marked "no longer exists". A
configuration version links to Config History while it is kept there, and is marked when the
configuration has changed since.

## Finding messages

**More filters** in Message Search: SMTP login, sending IP, VMTA, group, provider, cluster
node, SMTP response code (`421`, or a class such as `4xx`), number of attempts (at least, at
most) and configuration version. They combine with each other and with recipient, sender and
id; a filter alone is enough. The submission ID is the message id, which is what the SMTP
answer returns. The filters are part of the page address.

The filters on login, sending IP, group, response code and version use facts that only newer
messages have. The page says since when the configuration records them.

## What to know

- **Configuration version** is the version that was in force when the message was submitted,
  found by time. During the seconds of an Apply it can be the version before or after.
- **API credential**: mail handed in through the injection API reaches KumoMTA over SMTP from
  Iris, so its page shows the listener and the SMTP login Iris used, not the name of the
  injection credential.
- **Group** is what routing chose: a group, or a single VMTA where a rule or the default route
  names one. "None" means that no rule matched and no default route is set.
- **A search by a filter alone** reads the mail of the chosen time. On a large installation add
  a recipient, a sender or a shorter time, as a search for something rare can take long.
- **Messages of one submission** are not grouped. Search by sender and time, or by recipient.
- **A response code** matches a message when any of its recorded answers had it.
- **Refused submissions** (wrong login, From domain not allowed) never became a message and
  have no page.
- Message content is neither stored nor shown, and no password or key is part of the facts.
- The facts are removed with their message by the existing retention.

## API

- `GET /api/v1/messages/{id}/investigation` (`mail:read`)
- `GET /api/v1/messages` with `submitted_by`, `submitted_via`, `source_address`, `vmta`,
  `group`, `provider`, `node`, `response_code`, `attempts_min`, `attempts_max`,
  `config_version`
- `GET /api/v1/messages/filters`: the known values, and since when the facts exist
