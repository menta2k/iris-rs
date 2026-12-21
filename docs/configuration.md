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

`GET/PUT /api/v1/global-settings`: bounce domain, suppression TTL, auto-suppress
hard bounces, soft-bounce threshold, FBL verification requirement. These
override process-config render defaults.
