-- 0035_proxy_routes — whether each node can send from each address, directly or through
-- the proxy of the node that has it (spec 021).

CREATE TABLE proxy_route_checks (
    node_id    text NOT NULL,
    ip         text NOT NULL,
    owner_node text,
    endpoint   text NOT NULL DEFAULT '',                 -- '': without a proxy
    state      text NOT NULL,
    detail     text NOT NULL DEFAULT '',
    in_use     boolean NOT NULL DEFAULT true,            -- false: waits for Apply
    checked_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (node_id, ip, endpoint)
);

INSERT INTO alert_rules (name, kind, params, severity, for_secs) VALUES
    ('Proxy route failing', 'proxy_route_failing', '{}', 'critical', 300)
ON CONFLICT (name) DO NOTHING;
