# Plan: Shared sending limits

- `global_settings.cluster_throttles` (migration 0040) → `ConfigCatalog` → the existing snapshot
  field `global.cluster_throttles`. Earlier versions know that field, so the format stays.
- On if the file or the setting says so, and there is a cluster and a Redis address.
- `configure_redis_throttles` is in the init block, so the existing rolling restart applies it.
- API: the field in `/global-settings`, and `shared_limits: {clustered, from_file}` in the answer.
- Warm-up start: warning `SPLIT_BETWEEN_NODES`.
