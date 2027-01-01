# Research: Move waiting mail to another group

## R1. How waiting mail is moved

- **Decision**: KumoMTA's admin rebind request for the parts of the queue name, with `data = { tenant = <target>, iris_group = <target> }`, `always_flush = true` and a reason that carries the move id, the group before and the group after. Iris already sends this request, without data, for "Retry now".
- **Tried** (2027-01-01, KumoMTA 2026.12.14): six messages deferred in `cold@…` were delivered at once through `warm` after the request. A message that lands in another queue is logged by KumoMTA as `AdminRebind`.
- **Alternatives**: a `rebind_message` policy event (needs a policy change and a new policy format; not needed for a plain change of group).

## R2. What happens when the target cannot be used

- **Tried**: with a source of the target group that KumoMTA refuses (address with a mask), the messages leave the source queue, are in no queue, stay on disk with the new group, and are delivered through it after a restart with the group repaired. New mail for such a group is refused at submission with `421 4.3.0`.
- **Decision**: Iris refuses the move before anything is sent, when the target is not an enabled group or VMTA with at least one enabled member, when a member's address is not a single IP address, or when the node's applied configuration is not the saved one. After the move it counts what arrived (R4).
- KumoMTA offers no request that says whether a queue of a group can be resolved, so the check is Iris' own knowledge of the configuration.

## R3. Which queues can be moved

- The request selects by the parts of the name, not by the exact name. A queue without a group (`example.com`) would select every queue of that domain.
- **Decision**: a queue is movable only while the node has no other queue with mail that the same request would select (same parts, plus a part this one lacks); otherwise the move is refused with that reason. Queues of inbound routes (`iris_route_<n>`, `<group>@iris_route_<n>`) and of bounce handling are never movable.
- A target group that pins each message to one of its addresses names its queues `<group>-pin-<source>`. **Decision**: such a group is not offered as a target in this version.

## R4. Accounting

- The node reads the number waiting in the source queue right before the request.
- Every message that arrived in the target queue is an `AdminRebind` event whose reason carries the order id. Iris counts them. Tried: the mail server writes no such event for a message whose target it cannot resolve.
- `unaccounted = found − arrived`, never below zero, per queue. What is left in the source queue is not used: new mail keeps arriving there.
- Above zero when arrivals stop coming, the move ends as `incomplete`, the Queues page keeps showing it, and it is written to the audit log.

## R5. Not in this version

- Moving in parts (user story 5). A large backlog can be held by suspending the target queue first.
