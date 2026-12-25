-- 0020_tools_read_seed — grant the tools:read permission (spec 006, Tools →
-- Self Test) to the builtin roles that carry it in iris_core::builtin_role_permissions.
--
-- Spec 006 added Permission::ToolsRead to the Rust vocabulary (operator + viewer;
-- owner already has the wildcard) and gated GET /api/v1/tools/self-test on it, but
-- shipped no seed migration — so a freshly bootstrapped database drifted from the
-- vocabulary and operators/viewers could not reach Self Test. This closes that gap.
-- Idempotent: ON CONFLICT DO NOTHING, same pattern as 0010's cluster:read grant.
INSERT INTO role_permissions (role_id, permission)
SELECT r.id, 'tools:read'
FROM roles r
WHERE r.name IN ('operator', 'viewer')
ON CONFLICT DO NOTHING;
