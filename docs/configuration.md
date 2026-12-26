# Configuration

iris-rs reads process configuration from a YAML file (see
`configs/iris.example.yaml`) with environment-variable overrides. Operational
settings that change at runtime live in the database (`global-settings`).

## Process config (YAML + env)

| Concern | YAML | Env override |
|---------|------|--------------|
| Database DSN | `database.dsn` | `IRIS_DATABASE_DSN` / `IRIS_DATABASE_URL` |
| Redis address | `redis.addr` | `IRIS_REDIS_ADDR` / `IRIS_REDIS_URL` |
| Session secret | `auth.session_token_secret` | `IRIS_SESSION_SECRET` |
| Secrets cipher key (AES-GCM, 32 bytes) | — | `IRIS_CIPHER_KEY` / `IRIS_MONITORING_KEY` |
| kumod config path | `kumomta.config_path` | — |
| kumod restart hook | `kumomta.restart_command` / `restart_url` | — |
| Stub mode | `kumomta.stub`, `rspamd.stub` | `IRIS_KUMOMTA_STUB` |
| Bootstrap owner | — | `IRIS_BOOTSTRAP_ADMIN_EMAIL` / `IRIS_BOOTSTRAP_ADMIN_PASSWORD` |
| Optional LLM | — | `IRIS_LLM_API_KEY` / `IRIS_LLM_ENDPOINT` / `IRIS_LLM_MODEL` |

Required secrets are validated at startup; absent secrets fail fast. No secret
is ever logged or returned in an API response.

## Global settings (DB, runtime)

`GET/PUT /api/v1/global-settings`, or **Operations → Global settings**. Changes are
validated and audited.

| Setting | Meaning | Default | Takes effect |
|---------|---------|---------|--------------|
| `auto_suppress_hard_bounces` | Suppress when the recipient does not exist or is disabled | on | within 10 seconds |
| `suppression_ttl_secs` | Lifetime of new automatic suppressions, up to 10 years; 0 never expires | 30 days | within 10 seconds |
| `soft_bounce_threshold` | Suppress after this many final failures of unclear cause without a delivery in between, up to 1000; 0 is off. Failures over 30 days apart are not added up | 5 | within 10 seconds |
| `fbl_require_verification` | Complaints suppress only if their feedback loop is verified | on | within 10 seconds |
| `bounce_domain` | Domain of signed return addresses, if `verp.enabled`. Empty uses `verp.default_bounce_domain`, which stays accepted otherwise | empty | after Apply config |

While Postgres is down, each node keeps using the settings it read last.
