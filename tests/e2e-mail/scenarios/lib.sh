#!/usr/bin/env bash
# Shared helpers for mail-routing scenarios.
set -euo pipefail

SINK_CTRL="${SINK_CTRL:-http://localhost:8025}"
KUMOD_ADDR="${KUMOD_ADDR:-localhost:2525}"
INJECT="python3 $(dirname "${BASH_SOURCE[0]}")/../inject/smtp_inject.py"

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
