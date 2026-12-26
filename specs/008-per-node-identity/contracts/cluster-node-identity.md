# REST Contract: per-node cluster identity

New routes under the existing `/api/v1/cluster` group. All responses use the standard
envelope. Writes are **leader-only**: a follower returns `409` with a leader hint
(same as `register_node` / config apply). Auth is server-side RBAC.

## GET /api/v1/cluster/nodes

List all registered nodes with their identity. Permission: `cluster:read`.

**200**:
```json
{
  "data": [
    {
      "node_id": "iris-1",
      "status": "active",
      "hostname": "node1.example.com",
      "listeners": [
        {
          "id": "…", "name": "submission", "kind": "submission",
          "bind": "10.1.111.81", "port": 587, "hostname": "submit.example.com",
          "relay_allowlist": [], "tls_enabled": true,
          "tls_cert_path": "/etc/iris/tls/x.crt", "tls_key_path": "/etc/iris/tls/x.key",
          "require_auth": true, "max_message_size": 52428800,
          "allowed_from_domains": [], "enabled": true
        }
      ],
      "owned_egress_ips": ["185.117.188.126"],
      "proxy_endpoint": "10.1.111.81:5000"
    }
  ]
}
```
`tls_key_path` is a path only; no key material is ever returned.

## GET /api/v1/cluster/nodes/{node_id}

One node's identity. Permission: `cluster:read`. **404** if unknown node.

## PUT /api/v1/cluster/nodes/{node_id}/listeners

Replace the node's listener set. Permission: `cluster:write`. Leader-only.

**Request**:
```json
{ "listeners": [ { "name": "mx-public", "kind": "inbound-mx", "bind": "185.117.188.126", "port": 25, "hostname": "node1.example.com", "require_auth": false, "enabled": true } ] }
```
Server fills `id` for new entries and preserves ids for existing ones by `name`.

**Responses**:
- **200**: `{ "data": { …updated node identity… } }`
- **400**: validation error — bad bind IP, port out of range, unknown `kind`, empty
  name, or duplicate `bind:port` within the node. Nothing persisted.
- **403**: missing `cluster:write`.
- **404**: unknown node.
- **409**: not the leader (`{ "error": "this node is not the cluster leader; register on the leader node (current leader: iris-2)" }`).

## PUT /api/v1/cluster/nodes/{node_id}/egress

Set the node's owned egress IPs and proxy endpoint. Permission: `cluster:write`.
Leader-only.

**Request**:
```json
{ "owned_egress_ips": ["185.117.188.127"], "proxy_endpoint": "10.1.111.82:5000" }
```

**Responses**:
- **200**: `{ "data": { …updated node identity… } }`
- **400**: malformed IP or `proxy_endpoint`.
- **403** / **404** / **409**: as above.
- **409 (conflict)**: an egress IP is already owned by another node — body names the
  owning node. Distinguish from the leader-redirect 409 via a stable error code/field.

## Notes

- A successful write updates only the registry; the target node applies it on its next
  reconcile (~5s), no restart.
- Every write emits an audit record (actor, node id, change kind) with no secret values.
- These endpoints do not alter the existing single-node `/api/v1/listeners` CRUD, which
  continues to serve non-clustered deployments.
