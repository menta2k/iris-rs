-- 0036_node_services — whether KumoMTA and rspamd work on each node, and whether KumoMTA
-- loads the policy of Iris (spec 022).

CREATE TABLE node_services (
    node_id    text PRIMARY KEY CHECK (node_id <> ''),
    state      jsonb NOT NULL,
    checked_at timestamptz NOT NULL DEFAULT now()
);
