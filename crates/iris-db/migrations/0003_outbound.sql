-- 0003_outbound — outbound sending configuration (US2): listeners, VMTAs,
-- groups + members, routing rules, warmup schedules, blueprints, automation.

CREATE TABLE listeners (
    id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name            text NOT NULL UNIQUE,
    kind            text NOT NULL DEFAULT 'submission', -- inbound-mx | submission
    bind            text NOT NULL DEFAULT '0.0.0.0',
    port            integer NOT NULL,
    relay_allowlist text[] NOT NULL DEFAULT '{}',
    role            text NOT NULL DEFAULT '',
    tls_mode        text NOT NULL DEFAULT 'opportunistic',
    enabled         boolean NOT NULL DEFAULT true,
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE vmtas (
    id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name            text NOT NULL UNIQUE,
    ip_address      text NOT NULL,
    ehlo_domain     text NOT NULL,
    tls_mode        text NOT NULL DEFAULT 'opportunistic',
    egress_identity text,
    enabled         boolean NOT NULL DEFAULT true,
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE vmta_groups (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name       text NOT NULL UNIQUE,
    enabled    boolean NOT NULL DEFAULT true,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE vmta_group_members (
    group_id uuid NOT NULL REFERENCES vmta_groups(id) ON DELETE CASCADE,
    vmta_id  uuid NOT NULL REFERENCES vmtas(id) ON DELETE CASCADE,
    weight   integer NOT NULL DEFAULT 1,
    PRIMARY KEY (group_id, vmta_id)
);

CREATE TABLE routing_rules (
    id               uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    priority         integer NOT NULL DEFAULT 100,
    match_header     text,
    match_conditions jsonb NOT NULL DEFAULT '{}'::jsonb,
    match_recipient  text,
    match_sender_ip  text,
    mailclass        text NOT NULL DEFAULT 'default',
    egress_pool      text NOT NULL DEFAULT '',
    enabled          boolean NOT NULL DEFAULT true,
    created_at       timestamptz NOT NULL DEFAULT now(),
    updated_at       timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX routing_rules_priority_idx ON routing_rules (priority, id);

CREATE TABLE warmup_schedules (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    vmta_id    uuid REFERENCES vmtas(id) ON DELETE CASCADE,
    ip         text,
    curve      jsonb NOT NULL DEFAULT '{}'::jsonb,
    status     text NOT NULL DEFAULT 'active', -- active | paused | completed
    stage      integer NOT NULL DEFAULT 0,
    started_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE delivery_blueprints (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name       text NOT NULL UNIQUE,
    content    jsonb NOT NULL DEFAULT '{}'::jsonb,
    status     text NOT NULL DEFAULT 'draft',
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE automation_rules (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name       text NOT NULL UNIQUE,
    rule       jsonb NOT NULL DEFAULT '{}'::jsonb,
    status     text NOT NULL DEFAULT 'active',
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
