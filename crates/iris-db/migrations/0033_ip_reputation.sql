-- 0033_ip_reputation — warm-up that limits mail, and what is known about sending
-- addresses (spec 016).

ALTER TABLE warmup_schedules
    ADD COLUMN plan               integer[] NOT NULL DEFAULT '{}',
    ADD COLUMN stage_since        timestamptz,
    ADD COLUMN pause_reason       text CHECK (char_length(pause_reason) <= 300),
    ADD COLUMN paused_by_iris     boolean NOT NULL DEFAULT false,
    ADD COLUMN auto_resume        boolean NOT NULL DEFAULT false,
    ADD COLUMN max_bounce_rate    double precision NOT NULL DEFAULT 0.05
        CHECK (max_bounce_rate > 0 AND max_bounce_rate <= 1),
    ADD COLUMN max_deferral_rate  double precision NOT NULL DEFAULT 0.2
        CHECK (max_deferral_rate > 0 AND max_deferral_rate <= 1),
    ADD COLUMN max_complaint_rate double precision NOT NULL DEFAULT 0.001
        CHECK (max_complaint_rate > 0 AND max_complaint_rate <= 1),
    ADD COLUMN signals_since      timestamptz,
    ADD COLUMN good_since         timestamptz;

-- Schedules had no effect until now, and get none by an upgrade: they need a plan.
UPDATE warmup_schedules SET stage = 0, status = CASE status WHEN 'completed' THEN status ELSE 'draft' END;
UPDATE warmup_schedules w SET vmta_id = v.id FROM vmtas v
 WHERE w.vmta_id IS NULL AND v.ip_address = w.ip
   AND (SELECT count(*) FROM vmtas o WHERE o.ip_address = w.ip) = 1;

ALTER TABLE warmup_schedules
    ALTER COLUMN status SET DEFAULT 'draft',
    ADD CONSTRAINT warmup_status_check
        CHECK (status IN ('draft', 'active', 'paused', 'completed')),
    ADD CONSTRAINT warmup_plan_check
        CHECK (cardinality(plan) <= 90 AND 1 <= ALL (plan) AND 100000000 >= ALL (plan)),
    ADD CONSTRAINT warmup_stage_check
        CHECK (stage >= 0 AND (stage = 0 OR stage < cardinality(plan))),
    ADD CONSTRAINT warmup_running_check
        CHECK (status NOT IN ('active', 'paused')
               OR (vmta_id IS NOT NULL AND cardinality(plan) > 0));
CREATE UNIQUE INDEX warmup_schedules_running_idx ON warmup_schedules (vmta_id)
    WHERE status IN ('active', 'paused');
CREATE INDEX warmup_schedules_vmta_idx ON warmup_schedules (vmta_id);

CREATE TABLE warmup_events (
    id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    schedule_id uuid NOT NULL REFERENCES warmup_schedules (id) ON DELETE CASCADE,
    at          timestamptz NOT NULL DEFAULT now(),
    kind        text NOT NULL CHECK (kind IN ('created', 'changed', 'started', 'next_day',
                                              'paused', 'resumed', 'completed')),
    stage       integer NOT NULL,
    daily_limit integer,
    actor       text,                                    -- NULL: Iris itself
    detail      text NOT NULL DEFAULT '' CHECK (char_length(detail) <= 400)
);
CREATE INDEX warmup_events_schedule_idx ON warmup_events (schedule_id, id DESC);

ALTER TABLE ip_health ADD COLUMN reverse_dns jsonb;      -- { status, name, detail }

INSERT INTO alert_rules (name, kind, params, severity, for_secs) VALUES
    ('Warm-up paused', 'warmup_paused', '{}', 'warning', 0)
ON CONFLICT (name) DO NOTHING;
