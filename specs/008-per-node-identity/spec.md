# Feature Specification: Operator-managed per-node cluster identity (listeners + egress)

**Feature Branch**: `008-per-node-identity`

**Created**: 2026-12-26

**Status**: Draft

**Input**: User description: "Operator-managed per-node cluster identity (listeners + egress) via the API and web UI."

## Revision — consolidated into existing resources (2026-12-26)

The first implementation (shipped in v0.3.0) added a **separate "Node Identity"
page** that let an operator edit, per node, a full copy of that node's listeners
and egress IP list, stored on the `cluster_nodes` registry. Operator feedback: a
listener then existed in **two places** (the Listeners page and Node Identity),
with no clear source of truth, and the per-node egress IP list **duplicated the
VMTAs** that already pin egress IPs. This revision removes that duplication by
folding per-node scope **onto the resources that already exist**, so there is one
place for each concept:

- **Listener scope** — a listener gains an optional **Scope** = "All nodes"
  (default) or a specific cluster node (`Listener.node_id`). Each node renders
  the all-nodes listeners **plus** the ones scoped to itself (union). The
  separate per-node listener editor is retired; scope is a dropdown in the
  existing Listeners add/edit drawer. (Supersedes User Story 1 below.)
- **Egress ownership** — a VMTA gains an optional **Owner node**
  (`Vmta.owner_node`): the cluster node that physically binds that egress IP.
  Peers reach it through the owner's kumo-proxy. The per-node `owned_egress_ips`
  list is **removed** — ownership is derived from the VMTAs — eliminating the
  overlap the operator flagged. (Supersedes the egress half of User Story 2.)
- **Proxy endpoint** — each node's kumo-proxy address stays a genuine per-node
  fact in the registry, seeded from config and editable inline on the **Cluster
  Health** page (`cluster:write`). This is the only per-node setting that remains.

Authority/seed-once/leader-only/no-restart/byte-identical constraints below still
hold. Byte-identical is preserved because the default config leaves every
`node_id`/`owner_node` unset, so the renderer's node filter keeps the full
listener catalog and derives no proxy hop — producing the pre-feature Lua exactly.

The user stories and requirements below are retained for history; where they
describe a separate per-node editor or a registry-stored listener/egress list,
read them as superseded by this revision.

## User Scenarios & Testing *(mandatory)*

In a multi-node iris cluster, each node accepts and sends mail on its own network
interfaces. Today the set of listeners a node binds, and which egress IP addresses
it owns, can only be declared in that node's own on-disk config file and applied by
restarting the node; there is no way for an operator to see or change them from the
control plane. This feature makes a node's listeners and egress identity visible and
editable from the administrative UI and REST API, with the cluster's own registry as
the authoritative record.

### User Story 1 - Manage a node's listeners from the control plane (Priority: P1)

An operator opens the cluster view, selects a node, and sees that node's listeners
(each with its kind — inbound-MX or submission — bind address, port, announced
hostname, auth/TLS settings, relay allow-list, allowed-From domains, size limit, and
enabled flag). They add, edit, enable/disable, or remove a listener for that node and
save. The change takes effect on the target node without restarting it. This lets an
operator build a topology such as "node 1 has a submission listener on its private
IP, and every node has an MX listener on its own public IP" entirely from the UI.

**Why this priority**: This is the core gap. Without it, per-node listeners require
hand-editing each node's config file and restarting, which the product otherwise
hides behind the control plane. It delivers standalone value even if egress editing
(US2) is not yet present.

**Independent Test**: On a running multi-node cluster, add a submission listener to
one node via the UI/API, save, and confirm — without restarting that node — that the
node begins presenting that listener in its generated configuration, while other
nodes are unaffected.

**Acceptance Scenarios**:

1. **Given** a cluster node with existing listeners, **When** an operator views that
   node in the cluster UI, **Then** the node's current listeners are listed with all
   their attributes.
2. **Given** an operator editing a node, **When** they add a valid submission listener
   bound to that node's private IP and save, **Then** the listener is recorded against
   that node and, within the normal propagation interval, the node's generated config
   includes it — with no node restart.
3. **Given** a node with a listener, **When** an operator disables or removes it and
   saves, **Then** the node stops presenting that listener after propagation.
4. **Given** an operator without cluster-write permission, **When** they attempt to
   change a node's listeners, **Then** the change is refused and the node is unchanged.
5. **Given** an invalid listener (malformed bind address, out-of-range port, or an
   unknown kind), **When** the operator tries to save, **Then** it is rejected with a
   clear message and nothing is persisted.

---

### User Story 2 - Manage a node's egress identity (Priority: P2)

An operator selects a node and manages the egress IP addresses that node physically
owns, plus the proxy endpoint through which peer nodes reach those addresses. Saving
makes the cluster treat those addresses as sendable from that node (directly on the
owning node, and via the node's proxy from peers), so that, e.g., "node 2 egresses
from its own public IP" is configurable without touching a config file.

**Why this priority**: Egress identity is the second half of the per-node binding
story and is what the submit-here/egress-there topology depends on, but a cluster is
still useful with listener management alone, so it ranks below US1.

**Independent Test**: Assign a public IP to a node as an owned egress address via the
UI/API; confirm the owning node binds it directly and peer nodes are configured to
reach it through that node's proxy endpoint, without restarting any node.

**Acceptance Scenarios**:

1. **Given** a node, **When** an operator adds an owned egress IP and a proxy endpoint
   and saves, **Then** the cluster records them and nodes re-derive egress accordingly
   after propagation.
2. **Given** egress IP X already owned by node A, **When** an operator tries to assign
   X to node B, **Then** the conflict is detected and surfaced, and the second
   assignment does not silently override the first.
3. **Given** a malformed egress IP or proxy endpoint, **When** the operator saves,
   **Then** it is rejected with a clear message.

---

### User Story 3 - Config seeds once, registry governs thereafter (Priority: P3)

A node's on-disk identity is used only to seed the registry the first time that node
registers (when the registry has no record for it). After that, the registry is
authoritative: operator edits persist and win, and later changes to the node's config
file for these fields are ignored. A cluster where no operator has made any per-node
override produces exactly the same node configurations as before this feature existed.

**Why this priority**: This makes the authority model observable and guards against
regressions, but it is a correctness guarantee around US1/US2 rather than a
standalone operator task.

**Independent Test**: Start a fresh node whose config declares listeners; confirm its
identity is seeded into the registry. Then change the node's config file for those
fields and restart it; confirm the registry (and the node's rendered config) still
reflect the registry value, not the changed file. Separately, confirm a cluster with
no overrides renders byte-for-byte identically to the pre-feature baseline.

**Acceptance Scenarios**:

1. **Given** a node registering for the first time with a config-declared identity,
   **When** it registers, **Then** that identity seeds the registry record.
2. **Given** a node already recorded in the registry, **When** its config file changes
   those fields and it restarts, **Then** the registry value is retained and used.
3. **Given** a cluster with no operator overrides, **When** each node's configuration
   is generated, **Then** the output is identical to the pre-feature baseline.

### Edge Cases

- Two listeners on the same node bound to the same address and port — rejected as a
  conflict at save time.
- Editing a node that is currently offline/unreachable: the change is recorded in the
  registry and applied by the node when it next reconciles.
- Removing the last submission listener / all listeners from a node: allowed; the node
  simply binds nothing until listeners are added back (empty is a valid state).
- A listener referencing TLS certificate/key paths that do not exist on the node: the
  record is accepted (paths are node-local), but the node reports the problem through
  normal health/startup channels; secret material is never carried in the control
  plane.
- Assigning an egress IP already owned by another node (ownership conflict) — surfaced,
  not silently applied.
- A write attempted against a non-leader node — handled transparently so the operator
  does not need to know which node is the leader.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: Operators MUST be able to view, per cluster node, that node's listeners
  and egress identity (owned egress IP addresses and proxy endpoint).
- **FR-002**: Operators MUST be able to add, modify, enable/disable, and remove a
  specific node's listeners through the UI and the REST API.
- **FR-003**: A listener record MUST capture: name, kind (inbound-MX or submission),
  bind address, port, announced hostname, relay allow-list, TLS enabled plus
  certificate and key paths, require-auth flag, maximum message size, allowed-From
  domains, and enabled flag.
- **FR-004**: Operators MUST be able to set a node's owned egress IP addresses and its
  proxy endpoint through the UI and the REST API.
- **FR-005**: The cluster registry MUST be the authoritative source for each node's
  listeners and egress identity once a record exists for that node.
- **FR-006**: On a node's first registration (no existing registry record), the node's
  self-declared (config-file) identity MUST seed its registry record; subsequent
  config-file changes to these fields MUST NOT override the registry.
- **FR-007**: A change to a node's listeners or egress identity MUST take effect on the
  target node without requiring a node restart, applied within the cluster's normal
  configuration-propagation interval.
- **FR-008**: The system MUST validate all input at the API boundary — bind address is
  a valid IP, port is in the valid range, kind is one of the allowed values, egress IP
  addresses and proxy endpoint are well-formed — and reject invalid input with a clear
  message, persisting nothing.
- **FR-009**: The system MUST detect and surface egress-IP ownership conflicts (the
  same egress address claimed by more than one node) rather than silently overriding.
- **FR-010**: Write operations MUST require cluster-write authority and read/view
  operations MUST require cluster-read authority, enforced on the server; operations
  MUST succeed regardless of which node the operator's request reaches (writes are
  satisfied by the authoritative node transparently).
- **FR-011**: A cluster in which no operator override has been made MUST produce node
  configurations byte-for-byte identical to the pre-feature baseline.
- **FR-012**: Secret material MUST NOT be placed in generated configuration, audit
  records, or snapshots; TLS key material MUST remain referenced by node-local path, as
  existing listeners already do.
- **FR-013**: Editing per-node identity in a multi-node cluster MUST NOT change the
  behavior of the existing single-node listener management for non-clustered
  deployments.
- **FR-014**: All per-node identity changes MUST be recorded in the audit trail
  (who changed which node's identity, and when), without exposing secrets.

### Key Entities *(include if feature involves data)*

- **Node Identity**: the authoritative per-node record held in the cluster registry —
  the node's identifier, its listeners, its owned egress IP addresses, its proxy
  endpoint, and whether it has been seeded from config. Hostname and spool paths remain
  config-seeded and are out of scope for editing here.
- **Listener**: a single bound SMTP endpoint on a node, with the attributes listed in
  FR-003. Belongs to exactly one node.
- **Egress Ownership**: the association of an egress IP address to the single node that
  physically owns (binds) it; peers reach it through that node's proxy endpoint.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: An operator can configure the target topology — node 1 with a submission
  listener on its private IP, every node with an MX listener on its own public IP, and
  a chosen node owning a given public egress IP — entirely through the UI/API, editing
  zero config files and restarting zero nodes.
- **SC-002**: After a per-node identity change is saved, the target node reflects it in
  its generated configuration within one propagation interval (on the order of seconds,
  not requiring operator intervention).
- **SC-003**: A cluster with no operator overrides generates node configurations
  identical to the pre-feature baseline (verified by the existing determinism/golden
  checks).
- **SC-004**: 100% of invalid listener or egress inputs (bad IP, bad port, unknown
  kind, duplicate bind, conflicting egress owner) are rejected with an actionable
  message and leave stored identity unchanged.
- **SC-005**: Attempts to change per-node identity without cluster-write authority are
  refused 100% of the time, and no secret material appears in any generated config,
  audit entry, or snapshot.

## Assumptions

- The cluster registry already records per-node listeners and the render path already
  consumes per-node identity; this feature extends that registry to also persist owned
  egress IPs and proxy endpoint if not already stored, and adds operator read/write
  paths over it.
- The existing configuration-propagation mechanism (nodes periodically reconciling
  against the authoritative record) is the delivery vehicle for applying changes
  without a restart.
- The existing cluster read/write permissions and the existing leader-forwarding
  behavior for cluster writes are reused; no new permission model is introduced.
- Hostname and spool-path identity remain sourced from each node's config file and are
  out of scope for editing in this feature.
- Routing rules and virtual-MTA/egress-pool configuration already exist; the
  submit-here/egress-there routing recipe itself, cross-node SMTP relay, and any
  kumod/kumo-proxy installation or provisioning are out of scope.
