#!/usr/bin/env bash
# Shared helpers for mail-routing scenarios.
set -euo pipefail

SINK_CTRL="${SINK_CTRL:-http://localhost:8025}"
KUMOD_ADDR="${KUMOD_ADDR:-localhost:2525}"
IRIS="${IRIS:-http://localhost:8080}"
INJECT="python3 $(dirname "${BASH_SOURCE[0]}")/../inject/smtp_inject.py"

iris_get() { curl -fsS "$IRIS/api/v1/$1"; }

KUMOD_CTR="${KUMOD_CTR:-iris-e2e-mail-kumod-1-1}"
apply() { curl -fsS -X POST "$IRIS/api/v1/kumo-config/apply" -H 'Content-Type: application/json' -d '{}' >/dev/null; }
reload_count() { docker logs "$KUMOD_CTR" 2>&1 | grep -c 'config change detected' || true; }
# Apply the desired config and wait for kumod to actually hot-reload it (its
# config-epoch task logs a change on SIGHUP from the supervisor).
apply_and_wait_reload() {
  local b; b=$(reload_count); apply
  for _ in $(seq 1 25); do [ "$(reload_count)" -gt "$b" ] && break; sleep 1; done
  sleep 2
}

# The ingestor writes auto-suppressions to the Valkey suppression cache (the
# store kumod consults on egress), not the Postgres suppression_entries table
# the /suppressions API exposes. Assert against that cache.
VALKEY_CTR="${VALKEY_CTR:-iris-e2e-mail-valkey-1}"
suppression_cached() {
  docker exec "$VALKEY_CTR" valkey-cli EXISTS "suppress:$1" 2>/dev/null | grep -q '^1$'
}

# Poll iris mail-records for a recipient until one matches an optional type
# substring (kumod ingest is async via the log hook -> bridge -> stream).
# wait_for_mail_record <recipient> [type_substr] [tries]
wait_for_mail_record() {
  local recipient="$1" want="${2:-}" tries="${3:-30}"
  for _ in $(seq 1 "$tries"); do
    local hit
    hit=$(iris_get "mail-records?recipient=$recipient" 2>/dev/null | python3 -c "
import sys,json
try: rows=json.load(sys.stdin).get('data',[])
except Exception: rows=[]
want='$want'.lower()
for r in rows:
    if not want or want in str(r.get('type','')).lower():
        print(json.dumps(r)); break
" 2>/dev/null)
    [ -n "$hit" ] && { echo "$hit"; return 0; }
    sleep 1
  done
  return 1
}

sink_reset() { curl -fsS -X POST "$SINK_CTRL/reset" >/dev/null; }
sink_messages() { curl -fsS "$SINK_CTRL/messages"; }

# sink_behavior <recipient> <stage> <code> <message>
sink_behavior() {
  curl -fsS -X POST "$SINK_CTRL/behavior" \
    -d "{\"recipient\":\"$1\",\"stage\":\"$2\",\"code\":$3,\"message\":\"$4\"}" >/dev/null
}

# inject <mailclass> <to> [extra inject args...]
inject() {
  local cls="$1" to="$2"; shift 2
  $INJECT --addr "$KUMOD_ADDR" --from "sender@sender.test" --to "$to" \
    --header "X-Mail-Class:$cls" "$@"
}

# Wait until the sink has recorded at least N messages (delivery is async).
wait_for_messages() {
  local want="$1" tries="${2:-30}"
  for _ in $(seq 1 "$tries"); do
    local n; n=$(sink_messages | python3 -c 'import sys,json;print(len(json.load(sys.stdin)))')
    [ "$n" -ge "$want" ] && return 0
    sleep 1
  done
  echo "timeout waiting for $want messages (got $(sink_messages | python3 -c 'import sys,json;print(len(json.load(sys.stdin)))'))" >&2
  return 1
}

# Assert the single recorded message's field equals a value.
assert_last_field() {
  local field="$1" want="$2"
  local got; got=$(sink_messages | python3 -c "import sys,json;m=json.load(sys.stdin);print(m[-1].get('$field',''))")
  if [ "$got" = "$want" ]; then echo "  ok: last.$field == $want"; else
    echo "  FAIL: last.$field == '$got', expected '$want'" >&2; return 1; fi
}
