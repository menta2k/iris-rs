-- 0045_domain_onboarding — the guided setup of a sending domain (spec 038).

-- A routing rule can match the domain of the From address.
ALTER TABLE routing_rules ADD COLUMN match_sender_domain text;
DO $$
DECLARE name text;
BEGIN
    FOR name IN SELECT conname FROM pg_constraint
                WHERE conrelid = 'routing_rules'::regclass AND contype = 'c'
                  AND pg_get_constraintdef(oid) LIKE '%match_type%'
    LOOP
        EXECUTE format('ALTER TABLE routing_rules DROP CONSTRAINT %I', name);
    END LOOP;
END $$;
ALTER TABLE routing_rules ADD CONSTRAINT routing_rules_match_type_check
    CHECK (match_type IN ('', 'recipient_domain', 'recipient_email', 'sender_ip', 'mailclass',
                          'sender_domain'));

-- One per domain: what the operator chose and what the wizard itself made. The state of
-- the steps is not stored: it is worked out from the configuration each time.
CREATE TABLE domain_onboardings (
    domain         text PRIMARY KEY CHECK (domain = lower(domain)),
    state          text NOT NULL DEFAULT 'in_progress'
                   CHECK (state IN ('in_progress', 'active', 'abandoned')),
    -- The VMTA group for the mail of this domain.
    pool           text,
    -- Listeners whose Allowed From list gets the domain when it is activated.
    listeners      uuid[] NOT NULL DEFAULT '{}',
    test_recipient text,
    -- Steps left out on purpose: 'dmarc', 'bounce_domain'.
    skipped        text[] NOT NULL DEFAULT '{}',
    created_dkim   boolean NOT NULL DEFAULT false,
    created_rule   uuid REFERENCES routing_rules(id) ON DELETE SET NULL,
    -- Chooses the group for a test message before the rule is on. Not a credential.
    test_token     text NOT NULL,
    started_by     text NOT NULL,
    started_at     timestamptz NOT NULL DEFAULT now(),
    activated_by   text,
    activated_at   timestamptz,
    updated_at     timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE onboarding_tests (
    id        uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    domain    text NOT NULL REFERENCES domain_onboardings(domain) ON DELETE CASCADE,
    -- The sender of the test, unique for it: the mail log is searched for it.
    sender    text NOT NULL,
    recipient text NOT NULL,
    -- The group that was chosen then: a test of another group proves nothing.
    pool      text NOT NULL DEFAULT '',
    node      text NOT NULL DEFAULT '',
    sent_by   text NOT NULL,
    sent_at   timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX onboarding_tests_domain_idx ON onboarding_tests (domain, sent_at DESC);
