# Feature Specification: Routes between nodes through kumo-proxy

**Feature Branch**: `021-cluster-proxy`
**Created**: 2026-12-28
**Status**: Implemented
**Input**: "When we have a cluster setup the self test doesn't diagnose the actual routing between the hosts via kumo-proxy. kumo-proxy may not be installed at all on the nodes, although there are rules to route the traffic. Add this as functionality, along with a command inside iris that can install and configure the proxy on the node."

## User Scenarios & Testing

### User Story 1 - See whether every node can send from every address (Priority: P1)

A sending IP belongs to one node. The others send from it through the proxy of that node. The operator sees for every node whether this works, and if not, why.

**Why this priority**: Without a proxy, mail from these addresses fails on all nodes but one, and nothing in Iris says so.

**Independent Test**: Two nodes and a real kumo-proxy: stop the proxy, remove the address, or clear the endpoint. Self Test names each of these causes.

**Acceptance Scenarios**:

1. **Given** node B owns an address and has no proxy endpoint, **When** Self Test runs, **Then** it fails for node A and says that B needs a proxy.
2. **Given** an endpoint where nothing listens, or something that is not a proxy, **When** Self Test runs, **Then** it fails and says which of both.
3. **Given** a proxy on a host without the address, **When** Self Test runs, **Then** it fails for this address and passes for the others.
4. **Given** a node that has not reported lately, **When** Self Test runs, **Then** its routes are unknown, not good.
5. **Given** any check, **When** it runs, **Then** nothing outside the cluster is contacted and no mail is sent.

---

### User Story 2 - Set up the proxy of a node with one command (Priority: P1)

On the node, `sudo iris proxy install` sets the proxy up as a service, checks it, and tells the cluster its address.

**Independent Test**: On a fresh host with the kumomta package, run it twice: the first run leaves a running, enabled service, and the second one changes nothing.

**Acceptance Scenarios**:

1. **Given** the package is there, **When** the command runs, **Then** the proxy listens on the private address, survives a restart, and the endpoint is registered.
2. **Given** the package is missing, or the proxy was set up by hand, **When** it runs, **Then** it changes nothing and says what to do.
3. **Given** a public address, **When** it is asked to listen there, **Then** it refuses unless told explicitly, because the proxy has no login.
4. **Given** `--dry-run`, **When** it runs, **Then** it shows what it would do and changes nothing.
5. **Given** `iris proxy status`, **When** something is wrong, **Then** it says what, and the exit code is not 0.

---

### User Story 3 - Hear about it before and after (Priority: P2)

The operator is warned before applying a configuration whose routes do not work, and gets an alert when a route breaks later.

**Acceptance Scenarios**:

1. **Given** a route that fails, **When** the operator previews the configuration, **Then** it is listed, and Apply asks first.
2. **Given** a proxy that stops, **When** it stays away for five minutes, **Then** an incident opens, and ends when it works again.

### Edge Cases

- A proxy that wants a login: named as such. The generated policy has no credentials for it.
- A SOCKS5 server other than kumo-proxy cannot say whether it has the address: unknown.
- An owner that is no longer in the cluster: fails, with its name.
- Iris and KumoMTA in separate containers: the check for the node's own addresses can be wrong, so it only warns.
- Many addresses behind a proxy that is off: asked once, not once per address.

## Requirements

- **FR-001**: Every node MUST check its own routes regularly, using the same decision about routes as the generated policy.
- **FR-002**: A check MUST prove that the proxy answers as a proxy and that the address is on its host.
- **FR-003**: Self Test, Cluster Health and the preview of the configuration MUST show failing routes with the cause and what to do.
- **FR-004**: Reports older than three minutes MUST count as unknown.
- **FR-005**: There MUST be an alert for failing routes, on by default.
- **FR-006**: `iris proxy install` MUST be repeatable, MUST NOT replace files that it did not write, and MUST refuse public addresses by default.
- **FR-007**: `iris proxy install` MUST also work on a host without Iris configuration, without registering.
- **FR-008**: Without a cluster and without proxies, nothing MUST change; the generated policy stays the same in all cases.

## Success Criteria

- **SC-001**: A missing proxy is visible in Self Test within two minutes of starting the cluster.
- **SC-002**: From a node with the package to a working, registered proxy takes one command.

## Assumptions

- The nodes reach each other over private addresses. Who may connect to the proxy is limited by the firewall; the command shows what to allow.
- Iris does not install the kumomta package itself: it needs KumoMTA's package source, which the node has already.
