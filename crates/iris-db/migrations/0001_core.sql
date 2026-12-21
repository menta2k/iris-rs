-- 0001_core — identity, RBAC, audit, config-state, worker errors.
-- audit_entries and worker_error_logs are TimescaleDB hypertables; worker_error_logs
-- lives here (not US3) because the foundational worker supervisor writes to it.

CREATE EXTENSION IF NOT EXISTS timescaledb;

CREATE TABLE roles (
    id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name        text NOT NULL UNIQUE,
    description text NOT NULL DEFAULT '',
    builtin     boolean NOT NULL DEFAULT false,
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE role_permissions (
    role_id    uuid NOT NULL REFERENCES roles(id) ON DELETE CASCADE,
    permission text NOT NULL,
    PRIMARY KEY (role_id, permission)
);

CREATE TABLE users (
    id            uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    email         text NOT NULL UNIQUE,
    password_hash text NOT NULL,
    enabled       boolean NOT NULL DEFAULT true,
    mfa_secret    text,
    mfa_enrolled  boolean NOT NULL DEFAULT false,
    mfa_confirmed boolean NOT NULL DEFAULT false,
    created_at    timestamptz NOT NULL DEFAULT now(),
    updated_at    timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE user_roles (
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    role_id uuid NOT NULL REFERENCES roles(id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, role_id)
);

-- Singleton holding the last successfully applied policy + its checksums,
-- so the UI can detect drift and whether the next change needs a restart.
CREATE TABLE config_state (
    id            smallint PRIMARY KEY DEFAULT 1 CHECK (id = 1),
    content       text NOT NULL DEFAULT '',
    checksum      text NOT NULL DEFAULT '',
    init_checksum text NOT NULL DEFAULT '',
    applied_at    timestamptz,
    applied_by    text
);
INSERT INTO config_state (id) VALUES (1);

CREATE TABLE audit_entries (
    occurred_at   timestamptz NOT NULL DEFAULT now(),
    id            uuid NOT NULL DEFAULT gen_random_uuid(),
    actor_user_id uuid,
    actor_email   text,
    action        text NOT NULL,
    target_type   text,
    target_id     text,
    success       boolean NOT NULL,
    detail        jsonb NOT NULL DEFAULT '{}'::jsonb,
    request_id    text,
    PRIMARY KEY (occurred_at, id)
);
SELECT create_hypertable('audit_entries', 'occurred_at', if_not_exists => TRUE);
CREATE INDEX audit_entries_actor_idx ON audit_entries (actor_user_id, occurred_at DESC);

CREATE TABLE worker_error_logs (
    occurred_at timestamptz NOT NULL DEFAULT now(),
    id          uuid NOT NULL DEFAULT gen_random_uuid(),
    worker      text NOT NULL,
    error       text NOT NULL,
    context     jsonb NOT NULL DEFAULT '{}'::jsonb,
    PRIMARY KEY (occurred_at, id)
);
SELECT create_hypertable('worker_error_logs', 'occurred_at', if_not_exists => TRUE);
CREATE INDEX worker_error_logs_worker_idx ON worker_error_logs (worker, occurred_at DESC);
