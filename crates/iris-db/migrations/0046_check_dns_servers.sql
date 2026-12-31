-- DNS servers that Self Test and the domain checks ask, instead of the resolver of the
-- node. Empty: the resolver of the node.
ALTER TABLE global_settings
    ADD COLUMN check_dns_servers text[] NOT NULL DEFAULT '{}';
