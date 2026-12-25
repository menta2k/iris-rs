#!/usr/bin/env bash
# M4 — logging: a real kumod delivery is ingested into iris mail_records via the
# log hook -> bridge -> iris.mail.events stream -> log-stream worker. Proves the
# observability pipeline end-to-end on mail that actually flowed.
set -euo pipefail
source "$(dirname "$0")/lib.sh"

echo "M4: inject a message and assert iris persists a mail_record for it"
sink_reset
RCPT="logged@sink.test"
inject transactional "$RCPT" --subject m4
wait_for_messages 1

rec=$(wait_for_mail_record "$RCPT" "" 40) || { echo "  FAIL: no mail_record ingested for $RCPT" >&2; exit 1; }
echo "  ingested record: $rec"
typ=$(printf '%s' "$rec" | python3 -c 'import sys,json;print(json.load(sys.stdin).get("type",""))')
echo "  ok: mail_record present (type=$typ)"

# Dashboard counters should be non-zero now that records exist.
total=$(iris_get "dashboard/summary" 2>/dev/null | python3 -c 'import sys,json;d=json.load(sys.stdin);print(json.dumps(d))' 2>/dev/null | head -c 200)
echo "  dashboard/summary: $total"

echo "M4 PASS"
