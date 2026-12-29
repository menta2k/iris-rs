-- 0041_routing_rule_names — names of routing rules, and which rule a message matched (spec 029).
-- Additive: nodes still running the previous version keep working.

-- Empty: the name is made from what the rule matches.
ALTER TABLE routing_rules ADD COLUMN name text NOT NULL DEFAULT '';

-- The name of the rule at that time. Empty: no rule matched. Null: not known.
ALTER TABLE mail_records ADD COLUMN routing_rule text;
CREATE INDEX mail_records_routing_rule_idx ON mail_records (routing_rule, occurred_at DESC)
    WHERE routing_rule IS NOT NULL;
ALTER TABLE mail_events ADD COLUMN routing_rule text;

CREATE TABLE routing_stats_hourly (
    hour  timestamptz NOT NULL,
    rule  text NOT NULL,
    kind  text NOT NULL CHECK (kind IN ('delivered', 'bounced', 'expired', 'deferred')),
    count bigint NOT NULL CHECK (count >= 1),
    PRIMARY KEY (hour, rule, kind)
);
