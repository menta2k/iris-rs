-- 0031_domain_health — searching suppressions, bounce rules that work, checks of the
-- sending domains and DKIM rotation (spec 018).

-- Newest first, as the list shows them.
CREATE INDEX suppression_created_idx ON suppression_entries (created_at DESC, id);

-- Searching parts of an address. Only an index: without the extension it is slower.
DO $$
DECLARE
    opclass text;
BEGIN
    BEGIN
        CREATE EXTENSION IF NOT EXISTS pg_trgm WITH SCHEMA public;
    EXCEPTION WHEN OTHERS THEN
        RAISE NOTICE 'pg_trgm is not available: %', SQLERRM;
    END;
    SELECT format('%I.%I', n.nspname, c.opcname) INTO opclass
    FROM pg_opclass c JOIN pg_namespace n ON n.oid = c.opcnamespace
    WHERE c.opcname = 'gin_trgm_ops' LIMIT 1;
    IF opclass IS NOT NULL THEN
        EXECUTE format('CREATE INDEX suppression_address_search_idx
                        ON suppression_entries USING gin (lower(address) %s)', opclass);
    END IF;
END $$;

-- Why an address is suppressed.
CREATE INDEX dsn_recipient_lower_idx ON dsn_messages (lower(recipient), occurred_at DESC);
CREATE INDEX feedback_rcpt_lower_idx ON feedback_reports (lower(original_rcpt), occurred_at DESC);

-- Until now nothing used the rules. The built-in ones only repeated, partly wrongly, what
-- Iris decides by itself.
DELETE FROM bounce_rules WHERE builtin;
UPDATE bounce_rules SET action = 'soft' WHERE action = 'retry';
UPDATE bounce_rules SET classification = left(classification, 200) WHERE length(classification) > 200;
DELETE FROM bounce_rules
WHERE action NOT IN ('suppress', 'soft', 'ignore') OR length(pattern) NOT BETWEEN 3 AND 200
   OR min_attempts NOT BETWEEN 1 AND 100 OR suppress_ttl NOT BETWEEN 60 AND 315360000;
ALTER TABLE bounce_rules ADD COLUMN position integer;
UPDATE bounce_rules r SET position = n.position
FROM (SELECT id, row_number() OVER (ORDER BY created_at, id) AS position FROM bounce_rules) n
WHERE n.id = r.id;
ALTER TABLE bounce_rules
    ALTER COLUMN position SET NOT NULL,
    ALTER COLUMN classification SET DEFAULT '',        -- shown as a note
    ADD CHECK (position >= 1),
    ADD CHECK (length(pattern) BETWEEN 3 AND 200),
    ADD CHECK (length(classification) <= 200),
    ADD CHECK (action IN ('suppress', 'soft', 'ignore')),
    ADD CHECK (min_attempts BETWEEN 1 AND 100),
    ADD CHECK (suppress_ttl BETWEEN 60 AND 315360000),
    ADD CONSTRAINT bounce_rules_position_key UNIQUE (position) DEFERRABLE INITIALLY DEFERRED;

-- Failures of an address that matched a rule, since its last delivery.
CREATE TABLE bounce_rule_counters (
    rule_id uuid NOT NULL REFERENCES bounce_rules (id) ON DELETE CASCADE,
    address text NOT NULL,                             -- lowercase
    count   integer NOT NULL DEFAULT 1 CHECK (count >= 1),
    last_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (rule_id, address)
);
CREATE INDEX bounce_rule_counters_address_idx ON bounce_rule_counters (address);

-- The last check of each sending domain.
CREATE TABLE domain_health (
    domain     text PRIMARY KEY,
    status     text NOT NULL CHECK (status IN ('ok', 'warning', 'failing', 'unknown')),
    results    jsonb NOT NULL,
    checked_at timestamptz NOT NULL,
    changed_at timestamptz NOT NULL
);
CREATE TABLE domain_health_changes (
    id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    domain      text NOT NULL,
    at          timestamptz NOT NULL DEFAULT now(),
    from_status text NOT NULL,
    to_status   text NOT NULL,
    detail      text NOT NULL
);
CREATE INDEX domain_health_changes_domain_idx ON domain_health_changes (domain, at DESC);
CREATE INDEX domain_health_changes_at_idx ON domain_health_changes (at);

-- A second DKIM key. The keys here are the new one while pending, and the old one after
-- the switch, which messages on their way still need.
CREATE TABLE dkim_rotations (
    domain_id    uuid PRIMARY KEY REFERENCES dkim_domains (id) ON DELETE CASCADE,
    selector     text NOT NULL CHECK (length(selector) BETWEEN 1 AND 63),
    private_key  text,                                 -- encrypted; removed when retired
    public_key   text NOT NULL,
    state        text NOT NULL DEFAULT 'pending' CHECK (state IN ('pending', 'switched', 'retired')),
    old_selector text,
    created_at   timestamptz NOT NULL DEFAULT now(),
    switched_at  timestamptz,
    CHECK (state = 'pending' OR (old_selector IS NOT NULL AND switched_at IS NOT NULL)),
    CHECK (state = 'retired' OR private_key IS NOT NULL)
);

-- Keys that were deleted. Every node deletes its file, also one that was away meanwhile.
CREATE TABLE dkim_deleted_keys (
    domain     text NOT NULL,
    selector   text NOT NULL,
    deleted_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (domain, selector)
);
