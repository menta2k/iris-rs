-- 0032_alerting — alert rules, incidents and notifications about them (spec 015).

CREATE TABLE alert_rules (
    id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name        text NOT NULL UNIQUE CHECK (char_length(name) BETWEEN 1 AND 100),
    kind        text NOT NULL,
    params      jsonb NOT NULL DEFAULT '{}',
    severity    text NOT NULL CHECK (severity IN ('info', 'warning', 'critical')),
    for_secs    integer NOT NULL CHECK (for_secs BETWEEN 0 AND 86400),
    repeat_secs integer CHECK (repeat_secs BETWEEN 900 AND 604800),
    channels    uuid[] NOT NULL DEFAULT '{}',
    enabled     boolean NOT NULL DEFAULT true,
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE alert_incidents (
    id               bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    rule_id          uuid REFERENCES alert_rules (id) ON DELETE SET NULL,
    rule_name        text NOT NULL,
    subject          text NOT NULL CHECK (subject <> ''),
    node_id          text,                               -- if it is about one node
    state            text NOT NULL CHECK (state IN ('pending', 'open', 'resolved')),
    severity         text NOT NULL,
    summary          text NOT NULL,
    value            double precision,
    started_at       timestamptz NOT NULL DEFAULT now(),
    opened_at        timestamptz,
    good_since       timestamptz,
    bad_at           timestamptz NOT NULL DEFAULT now(), -- last known to be bad
    resolved_at      timestamptz,
    acknowledged_by  text,
    acknowledged_at  timestamptz,
    silenced         boolean NOT NULL DEFAULT false,
    last_notified_at timestamptz,
    reminders        integer NOT NULL DEFAULT 0,
    CHECK ((state = 'resolved') = (resolved_at IS NOT NULL)),
    CHECK (state <> 'open' OR opened_at IS NOT NULL)
);
CREATE UNIQUE INDEX alert_incidents_current_idx ON alert_incidents (rule_id, subject)
    WHERE state <> 'resolved';
CREATE INDEX alert_incidents_started_idx ON alert_incidents (started_at DESC, id DESC);
CREATE INDEX alert_incidents_resolved_idx ON alert_incidents (resolved_at);

CREATE TABLE alert_events (
    id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    incident_id bigint NOT NULL REFERENCES alert_incidents (id) ON DELETE CASCADE,
    at          timestamptz NOT NULL DEFAULT now(),
    kind        text NOT NULL CHECK (kind IN ('opened', 'notified', 'failed', 'acknowledged',
                                              'note', 'silenced', 'resolved')),
    actor       text,
    text        text NOT NULL CHECK (char_length(text) <= 1000)
);
CREATE INDEX alert_events_incident_idx ON alert_events (incident_id, id);

CREATE TABLE alert_silences (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    rule_id    uuid REFERENCES alert_rules (id) ON DELETE CASCADE,
    subject    text,
    until      timestamptz NOT NULL,
    reason     text NOT NULL CHECK (char_length(reason) BETWEEN 1 AND 200),
    created_by text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    CHECK (rule_id IS NOT NULL OR subject IS NOT NULL),
    CHECK (until <= created_at + interval '30 days 1 minute')
);

-- What is still to be sent. Written together with the change of the incident.
CREATE TABLE alert_outbox (
    id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    seq          bigint GENERATED ALWAYS AS IDENTITY,
    incident_id  bigint NOT NULL REFERENCES alert_incidents (id) ON DELETE CASCADE,
    channel_id   uuid NOT NULL REFERENCES notification_channels (id) ON DELETE CASCADE,
    event        text NOT NULL,                          -- opened, reminder-<n> or resolved
    attempts     integer NOT NULL DEFAULT 0,
    created_at   timestamptz NOT NULL DEFAULT now(),
    next_at      timestamptz NOT NULL DEFAULT now(),
    leased_until timestamptz,
    sent_at      timestamptz,
    gave_up      boolean NOT NULL DEFAULT false,
    error        text,
    UNIQUE (incident_id, channel_id, event)
);
CREATE INDEX alert_outbox_waiting_idx ON alert_outbox (next_at)
    WHERE sent_at IS NULL AND NOT gave_up;

-- Counted every 30 seconds; imports can be large.
CREATE INDEX suppression_entries_found_idx ON suppression_entries (created_at)
    WHERE source NOT IN ('manual', 'import', 'log-import');

-- The last look at the blocklists for each sending address.
CREATE TABLE ip_health (
    ip            text PRIMARY KEY,
    listed_on     jsonb NOT NULL DEFAULT '[]',           -- [{ zone, since, detail }]
    unknown_lists text[] NOT NULL DEFAULT '{}',
    checked_at    timestamptz NOT NULL
);

INSERT INTO alert_rules (name, kind, params, severity, for_secs) VALUES
    ('Worker stalled', 'worker_stalled', '{}', 'critical', 60),
    ('Node not seen', 'node_silent', '{}', 'critical', 60),
    ('Configuration not taken', 'config_not_taken', '{}', 'warning', 600),
    ('Deployment stopped', 'deployment_stopped', '{}', 'critical', 0),
    ('Queue too large', 'queue_size', '{"limit": 10000}', 'warning', 900),
    ('Queue too old', 'queue_age', '{"limit": 24}', 'warning', 900),
    ('Many bounces', 'bounce_rate',
     '{"limit": 10, "by": "provider", "min_messages": 100}', 'warning', 600),
    ('Many deferrals', 'deferral_rate',
     '{"limit": 50, "by": "provider", "min_messages": 100}', 'warning', 1800),
    ('Many complaints', 'complaint_rate',
     '{"limit": 0.1, "by": "provider", "min_messages": 1000}', 'critical', 600),
    ('Certificate close to expiry', 'certificate_expiry', '{"days": 14}', 'warning', 0),
    ('Domain failing', 'domain_failing', '{}', 'critical', 600),
    ('Sending IP on a blocklist', 'ip_listed', '{}', 'critical', 0),
    ('Suppressions rising', 'suppressions_rising', '{"limit": 5}', 'warning', 0);

INSERT INTO role_permissions (role_id, permission)
SELECT r.id, 'alerts:read' FROM roles r WHERE r.name IN ('operator', 'security_admin', 'viewer')
ON CONFLICT DO NOTHING;
INSERT INTO role_permissions (role_id, permission)
SELECT r.id, 'alerts:write' FROM roles r WHERE r.name = 'operator'
ON CONFLICT DO NOTHING;
