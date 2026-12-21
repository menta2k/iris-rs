-- 0006_inbound — US5: inbound routes (maildir/forward/webhook + optional rspamd
-- scan) and the rspamd filter-results hypertable.

CREATE TABLE inbound_routes (
    id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    domain      text NOT NULL,
    type        text NOT NULL DEFAULT 'maildir',   -- maildir | forward | webhook
    destination text NOT NULL DEFAULT '',          -- path | smarthost | webhook url
    spam_scan   text NOT NULL DEFAULT 'off',        -- off | tag | enforce
    enabled     boolean NOT NULL DEFAULT true,
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now(),
    UNIQUE (domain)
);
CREATE INDEX inbound_routes_domain_idx ON inbound_routes (domain);

CREATE TABLE rspamd_filter_results (
    occurred_at timestamptz NOT NULL DEFAULT now(),
    id          uuid NOT NULL DEFAULT gen_random_uuid(),
    message_id  text NOT NULL,
    score       double precision NOT NULL DEFAULT 0,
    action      text NOT NULL DEFAULT 'no action',
    symbols     jsonb NOT NULL DEFAULT '{}'::jsonb,
    PRIMARY KEY (occurred_at, id)
);
SELECT create_hypertable('rspamd_filter_results', 'occurred_at', if_not_exists => TRUE);
CREATE INDEX rspamd_results_msg_idx ON rspamd_filter_results (message_id, occurred_at DESC);
