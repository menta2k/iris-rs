-- 0002_seed_roles — seed the four built-in roles and their permission grants.
-- Canonical vocabulary mirrors iris_core::builtin_role_permissions; the
-- bootstrap seed test asserts these stay in sync.

INSERT INTO roles (name, description, builtin) VALUES
    ('owner',          'Full control (wildcard)',            true),
    ('operator',       'Day-to-day sending operations',      true),
    ('security_admin', 'User, access & audit administration', true),
    ('viewer',         'Read-only visibility',               true)
ON CONFLICT (name) DO NOTHING;

-- owner: wildcard
INSERT INTO role_permissions (role_id, permission)
SELECT id, '*' FROM roles WHERE name = 'owner'
ON CONFLICT DO NOTHING;

-- operator
INSERT INTO role_permissions (role_id, permission)
SELECT r.id, p FROM roles r CROSS JOIN (VALUES
    ('vmta:read'), ('vmta:write'), ('routing:read'), ('routing:write'),
    ('mail:read'), ('queue:read'), ('queue:control'), ('service:control'),
    ('worker-logs:read'), ('dkim:read'), ('dkim:write'),
    ('suppression:read'), ('suppression:write'), ('webhook:read'), ('webhook:write'),
    ('rspamd:read'), ('dashboard:read'), ('settings:read'), ('settings:write'),
    ('monitoring:read'), ('monitoring:write')
) AS v(p)
WHERE r.name = 'operator'
ON CONFLICT DO NOTHING;

-- security_admin
INSERT INTO role_permissions (role_id, permission)
SELECT r.id, p FROM roles r CROSS JOIN (VALUES
    ('user:read'), ('user:write'), ('audit:read'), ('dashboard:read'),
    ('mail:read'), ('queue:read'), ('worker-logs:read'),
    ('injection:read'), ('injection:write')
) AS v(p)
WHERE r.name = 'security_admin'
ON CONFLICT DO NOTHING;

-- viewer
INSERT INTO role_permissions (role_id, permission)
SELECT r.id, p FROM roles r CROSS JOIN (VALUES
    ('vmta:read'), ('routing:read'), ('mail:read'), ('queue:read'),
    ('dkim:read'), ('suppression:read'), ('webhook:read'), ('rspamd:read'),
    ('dashboard:read'), ('user:read'), ('audit:read'), ('settings:read'),
    ('worker-logs:read'), ('injection:read'), ('monitoring:read')
) AS v(p)
WHERE r.name = 'viewer'
ON CONFLICT DO NOTHING;
