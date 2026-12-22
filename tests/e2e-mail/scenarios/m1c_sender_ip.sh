#!/usr/bin/env bash
# M1c — routing by sender IP: a routing rule with match_sender_ip selects the
# egress pool from the client's source IP (not a header or recipient). Inject
# from a container bound to a fixed IP with NO X-Mail-Class header, so only the
# sender-IP rule can match; assert the sink sees the mapped VMTA's EHLO + IP.
set -euo pipefail
source "$(dirname "$0")/lib.sh"

NET="${MAIL_NET:-iris-e2e-mail_mail}"
SRCIP="${SRCIP:-10.70.0.60}"
INJECT_DIR="$(cd "$(dirname "$0")/../inject" && pwd)"
RULE='{"priority":5,"match_sender_ip":"'"$SRCIP"'","egress_pool":"transactional","enabled":%s}'

RID=""
restore() {
  [ -n "$RID" ] && curl -fsS -X PATCH "$IRIS/api/v1/routing-rules/$RID" \
    -H 'Content-Type: application/json' -d "$(printf "$RULE" false)" >/dev/null 2>&1 || true
  apply_and_wait_reload || true
}
trap restore EXIT

echo "M1c: route by sender IP $SRCIP -> transactional pool (v-transactional)"
RID=$(curl -fsS -X POST "$IRIS/api/v1/routing-rules" -H 'Content-Type: application/json' \
  -d "$(printf "$RULE" true)" | python3 -c 'import sys,json;print(json.load(sys.stdin)["data"]["id"])')
echo "  created sender-IP routing rule $RID"
apply_and_wait_reload

sink_reset
# Inject from a container with the fixed source IP, straight to kumod-1, no header.
docker run --rm --network "$NET" --ip "$SRCIP" -v "$INJECT_DIR":/app:ro python:3.12-alpine \
  python3 /app/smtp_inject.py --addr 10.70.0.31:2525 \
  --from sender@sender.test --to user@sink.test --subject m1c

wait_for_messages 1
assert_last_field ehlo "v-transactional.egress.test"
assert_last_field peer_ip "10.70.0.31"
echo "M1c PASS"
