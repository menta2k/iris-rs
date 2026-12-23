-- 0015_routing_match_type — let a routing rule declare WHAT it matches on.
--
-- Until now recipient matching was domain-only. This adds a `match_type`
-- discriminator so a rule can match a recipient DOMAIN, a full recipient EMAIL
-- address, a sender IP/CIDR, or a mailclass header. Forward-only and additive;
-- an empty value means "infer from the populated legacy column" so existing
-- rows keep their current (domain / sender-IP / header) behaviour.

ALTER TABLE routing_rules
    ADD COLUMN IF NOT EXISTS match_type text NOT NULL DEFAULT ''
        CHECK (match_type IN ('', 'recipient_domain', 'recipient_email', 'sender_ip', 'mailclass'));
