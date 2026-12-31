-- 0044_suppression_causes — suppression by cause, and how long mail is retried (spec 037).
-- Additive: nodes still running the previous version keep working.

-- What a cause of failed deliveries means for the recipient. Only the causes that are the
-- recipient's own state have a policy.
CREATE TABLE cause_policies (
    cause       text PRIMARY KEY
                CHECK (cause IN ('domain_missing', 'mailbox_missing', 'mailbox_full', 'mailbox_disabled')),
    mode        text NOT NULL CHECK (mode IN ('off', 'watch', 'on')),
    -- So many failures within the period suppress.
    threshold   integer NOT NULL CHECK (threshold BETWEEN 1 AND 100),
    period_secs integer CHECK (period_secs BETWEEN 60 AND 2592000),
    -- Seconds, for the first, second and every later suppression. 0: for good.
    durations   integer[] NOT NULL CHECK (cardinality(durations) BETWEEN 1 AND 3),
    updated_at  timestamptz NOT NULL DEFAULT now(),
    CHECK ((threshold = 1) = (period_secs IS NULL))
);

-- As before this version: a bad address is suppressed at once, for the time in Global
-- settings, unless the operator switched that off. A full mailbox only counted as unclear.
INSERT INTO cause_policies (cause, mode, threshold, period_secs, durations)
SELECT c.cause,
       CASE WHEN c.cause = 'mailbox_full' THEN 'watch'
            WHEN g.auto_suppress_hard_bounces THEN 'on'
            WHEN c.cause = 'domain_missing' THEN 'watch'
            ELSE 'off' END,
       c.threshold, c.period_secs,
       CASE WHEN c.durations IS NOT NULL THEN c.durations
            ELSE ARRAY[least(greatest(g.suppression_ttl_secs, 0), 315360000)::integer] END
FROM (VALUES ('domain_missing', 1, NULL::integer, ARRAY[2592000]),
             ('mailbox_missing', 1, NULL, NULL),
             ('mailbox_disabled', 1, NULL, NULL),
             ('mailbox_full', 3, 259200, ARRAY[604800, 2592000]))
     AS c (cause, threshold, period_secs, durations),
     (SELECT coalesce(max(suppression_ttl_secs), 2592000) AS suppression_ttl_secs,
             coalesce(bool_or(auto_suppress_hard_bounces), true) AS auto_suppress_hard_bounces
      FROM global_settings) AS g;

-- One row per failure that counts towards a threshold. `target`: the address in lower
-- case, or `@domain`.
CREATE TABLE cause_failures (
    target text NOT NULL,
    cause  text NOT NULL,
    at     timestamptz NOT NULL
);
CREATE INDEX cause_failures_target_idx ON cause_failures (target, cause, at);
CREATE INDEX cause_failures_at_idx ON cause_failures (at);

-- Which of the durations the last suppression used.
CREATE TABLE cause_history (
    target  text NOT NULL,
    cause   text NOT NULL,
    step    integer NOT NULL CHECK (step >= 0),
    last_at timestamptz NOT NULL,
    PRIMARY KEY (target, cause)
);

-- What the policies did, and what those on watch would have done.
CREATE TABLE cause_events (
    at       timestamptz NOT NULL DEFAULT now(),
    cause    text NOT NULL,
    target   text NOT NULL,
    kind     text NOT NULL CHECK (kind IN ('suppressed', 'would')),
    failures integer NOT NULL,
    step     integer NOT NULL DEFAULT 0
);
CREATE INDEX cause_events_at_idx ON cause_events (at DESC);

-- A rule can give the answers it matches a cause; the policy of the cause then decides.
ALTER TABLE bounce_rules ADD COLUMN cause text
    CHECK (cause IN ('domain_missing', 'mailbox_missing', 'mailbox_full', 'mailbox_disabled',
                     'content', 'sender_blocked', 'temporary'));
DO $$
DECLARE name text;
BEGIN
    FOR name IN SELECT conname FROM pg_constraint
                WHERE conrelid = 'bounce_rules'::regclass AND contype = 'c'
                  AND pg_get_constraintdef(oid) LIKE '%action%suppress%'
    LOOP
        EXECUTE format('ALTER TABLE bounce_rules DROP CONSTRAINT %I', name);
    END LOOP;
END $$;
ALTER TABLE bounce_rules
    ADD CONSTRAINT bounce_rules_action_check
        CHECK (action IN ('suppress', 'soft', 'ignore', 'assign')),
    ADD CONSTRAINT bounce_rules_assign_check CHECK ((action = 'assign') = (cause IS NOT NULL));

-- The cause of a failure, as judged when it was stored. Null: no failure, or not known.
ALTER TABLE mail_records ADD COLUMN cause text;
ALTER TABLE mail_events ADD COLUMN cause text;

-- How long a message is retried. Null: as long as KumoMTA does by itself.
ALTER TABLE global_settings ADD COLUMN max_retry_secs integer
    CHECK (max_retry_secs BETWEEN 600 AND 2592000);
