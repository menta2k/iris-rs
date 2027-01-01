# Moving waiting mail to another group

Routing rules decide where a message goes when it arrives. A rule that is added later does
not change mail that is already waiting: it keeps retrying from the addresses it was given.
When a receiver defers mail from one group of addresses, for example new addresses that are
not warmed up, **Queues** can move the waiting mail to another group.

## How to

1. **Queues** → open the queue → **Move waiting mail to another group** → **Choose a group…**
2. Iris shows how many messages would move. Tick **Also the waiting mail for the other
   domains of …** to move the queues of all domains of that provider at once.
3. Choose the group, give a reason if you like, and confirm.

The mail is sent from the new group at once. Mail that arrives later still follows the
routing rules: add or change a rule if new mail should use the other group too.

The account needs the permission to control queues, as for suspend, retry and bounce. Every
move is in the audit log (`queue.move`).

## What Iris checks first

KumoMTA does not say whether it can use a group. Mail that is moved to a group it cannot use
leaves every queue and stays on disk until KumoMTA is restarted. So nothing is moved unless:

- the target is an enabled group with at least one enabled VMTA, and every enabled VMTA of
  it has a single IP address;
- or the target is a single VMTA that a routing rule or the default route already sends to
  (KumoMTA knows a single VMTA as a target only then);
- the saved configuration is applied, on every node;
- no other move of the same queue is running.

Not movable: mail of inbound routes, bounces that Iris evaluates, and a queue whose name
has fewer parts than another queue with mail on the same node, for example a queue without
a group next to one with a group for the same domain, or a queue without a campaign next to
one with a campaign (KumoMTA would move those too).
A group that pins each message to one of its addresses cannot be a target yet.

## What Iris counts afterwards

Every node reports how many messages it found in the queue. KumoMTA logs each message that
arrived in its new queue, and Iris counts those, also after the page has answered.

| Result | Meaning |
|---|---|
| Done | Every message that was found arrived in the new queue. |
| Check needed | A node did not answer or its request failed, or messages that were found were not seen in the new queue. A large queue shows this until all have arrived. |
| Nothing moved | No node carried the move out. |
| Running | The nodes need longer than the request waits; the list shows the result. |

Messages can be missing from the count because they were delivered or bounced in the moment
of the move: look at Mail Logs. If they are really missing, look for
`failed to resolve queue` in KumoMTA's log on the node, repair the group, apply, and restart
KumoMTA on that node: it loads the messages from disk into the repaired group.

**Queues** lists the moves of the last 24 hours and keeps a warning for each one that needs
a check.

## Where a move shows

- **Mail Logs**, event type `AdminRebind`: one line per moved message, "Moved from … to …"
  with the reason.
- The message's **investigation page**: "Moved by an administrator" in its timeline.
- **Audit log**: `queue.move` with the numbers, and `queue.move_result` if the result changed after the page had answered.

## API

- `GET /api/v1/queues/move/options?queue=<name>` or `?provider=<key>`
- `POST /api/v1/queues/move` with `{ "queue" | "provider", "target", "reason" }`
- `GET /api/v1/queues/moves`

## Limits

- All nodes need this version: an older node cannot carry out a move.
- A large backlog leaves the new group as fast as its limits allow. To hold it back,
  suspend the new queue first and resume it when ready.
- Only whole queues are moved, not single messages.
