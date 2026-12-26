-- 0021_per_node_scope — spec 008 (consolidation). Per-node scope moves onto the
-- shared resource tables, so there is a single source of truth and no separate
-- per-node registry copy of listeners/egress:
--
--  * listeners.node_id  — NULL = "all nodes" (the shared catalog, unchanged
--    behavior); a node id = this listener renders only on that node (in addition
--    to the all-nodes listeners). The renderer filters per node.
--  * vmtas.owner_node   — NULL = unmanaged (unchanged); a node id = that node
--    physically binds this egress IP, and peers reach it via that node's
--    kumo-proxy. Replaces the registry's owned_egress_ips list (now derived).
--
-- Both are nullable with no default, so existing rows read as NULL and the
-- rendered policy stays byte-identical until an operator sets a scope.
ALTER TABLE listeners ADD COLUMN IF NOT EXISTS node_id text;
ALTER TABLE vmtas ADD COLUMN IF NOT EXISTS owner_node text;
