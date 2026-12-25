#!/usr/bin/env bash
# M5 — inbound rspamd enforce: an inbound route for sink.test with
# spam_scan=enforce makes the generated policy call rspamd at reception and
# reject (550) when rspamd says 'reject'. Ham (no action) is accepted and
# delivered; spam is rejected at reception and never reaches the sink.
set -euo pipefail
source "$(dirname "$0")/lib.sh"

RSPAMD_CTRL="${RSPAMD_CTRL:-http://localhost:11333}"
apply() { curl -fsS -X POST "$IRIS/api/v1/kumo-config/apply" -H 'Content-Type: application/json' -d '{}' >/dev/null; }
reload_count() { docker logs iris-e2e-mail-kumod-1-1 2>&1 | grep -c 'config change detected' || true; }
verdict() { curl -fsS -X POST "$RSPAMD_CTRL/verdict" -H 'Content-Type: application/json' -d "$1" >/dev/null; }

RID=""
restore() {
  [ -n "$RID" ] && curl -fsS -X DELETE "$IRIS/api/v1/inbound-routes/$RID" >/dev/null 2>&1 || true
  curl -fsS -X POST "$RSPAMD_CTRL/reset" >/dev/null 2>&1 || true
  local b; b=$(reload_count); apply || true
  for _ in $(seq 1 20); do [ "$(reload_count)" -gt "$b" ] && break; sleep 1; done
}
trap restore EXIT

echo "M5: inbound rspamd enforce on sink.test"
RID=$(curl -fsS -X POST "$IRIS/api/v1/inbound-routes" -H 'Content-Type: application/json' \
  -d '{"domain":"sink.test","kind":"forward","destination":"relay.test","spam_scan":"enforce","enabled":true}' \
  | python3 -c 'import sys,json;print(json.load(sys.stdin)["data"]["id"])')
echo "  created inbound route $RID (spam_scan=enforce)"

before=$(reload_count); apply
for _ in $(seq 1 25); do [ "$(reload_count)" -gt "$before" ] && break; sleep 1; done
sleep 2

# --- ham: rspamd returns 'no action' -> accepted + delivered ---
curl -fsS -X POST "$RSPAMD_CTRL/reset" >/dev/null
sink_reset
if inject transactional ham@sink.test --subject ham; then
  echo "  ok: ham accepted at reception"
else
  echo "  FAIL: ham was rejected" >&2; exit 1
fi
if wait_for_messages 1; then
  echo "  ok: ham delivered to sink"
else
  echo "  FAIL: ham not delivered" >&2; exit 1
fi

# --- spam: rspamd returns 'reject' -> rejected at reception, never delivered ---
verdict '{"action":"reject","score":15.0,"symbol":"E2E_SPAM"}'
sink_reset
if inject transactional spam@sink.test --subject spam 2>/tmp/m5_spam.err; then
  echo "  FAIL: spam was accepted despite enforce" >&2; exit 1
else
  echo "  ok: spam rejected at reception ($(grep -o 'REJECTED [0-9]*' /tmp/m5_spam.err || echo 550))"
fi
sleep 3
n=$(curl -fsS "$SINK_CTRL/messages" | python3 -c 'import sys,json;print(len(json.load(sys.stdin)))')
if [ "$n" -eq 0 ]; then
  echo "  ok: sink empty — spam never delivered"
  echo "M5 PASS"
else
  echo "  FAIL: sink received the spam message" >&2; exit 1
fi
