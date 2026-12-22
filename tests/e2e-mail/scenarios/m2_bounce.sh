#!/usr/bin/env bash
# M2 — bounces: the sink rejects a recipient with a permanent 5xx, so the real
# kumod records a Bounce; iris ingests it (type=Bounce) and auto-suppresses the
# hard-bounced recipient. Proves bounce handling + suppression end-to-end.
set -euo pipefail
source "$(dirname "$0")/lib.sh"

RCPT="nouser@sink.test"
echo "M2: sink hard-rejects $RCPT at RCPT (550); expect a Bounce record + suppression"
sink_reset
sink_behavior "$RCPT" rcpt 550 "5.1.1 no such user"
inject transactional "$RCPT" --subject m2

rec=$(wait_for_mail_record "$RCPT" "bounce" 40) || {
  echo "  FAIL: no Bounce mail_record ingested for $RCPT" >&2
  echo "  (all records for rcpt:)" >&2
  iris_get "mail-records?recipient=$RCPT" >&2 || true
  exit 1
}
echo "  ok: Bounce record ingested: $rec"

# Auto-suppression of the hard-bounced recipient (written to the Valkey
# suppression cache that kumod consults on egress).
for _ in $(seq 1 15); do
  if suppression_cached "$RCPT"; then
    echo "  ok: $RCPT auto-suppressed (Valkey cache) after hard bounce"
    echo "M2 PASS"; exit 0
  fi
  sleep 1
done
echo "  FAIL: $RCPT was not auto-suppressed in the Valkey cache" >&2
exit 1
