#!/usr/bin/env bash
# M2b — async DSN capture + VERP decode: a delivery-status notification arrives
# at the bounce catcher with a VERP-encoded return-path. iris VERP-decodes the
# original recipient, classifies the failure, records a dsn_messages row, and
# auto-suppresses the recipient. Posts the DSN to iris's DSN ingest endpoint.
set -euo pipefail
source "$(dirname "$0")/lib.sh"

# VERP return-path encodes the original recipient: bounce+<user>=<domain>@...
VERP="bounce+bob=sink.test@bounce.test"
RCPT="bob@sink.test"   # what decode_verp must recover
RAW='Reporting-MTA: dns; mx.sink.test
Final-Recipient: rfc822; bob@sink.test
Action: failed
Status: 5.1.1
Diagnostic-Code: smtp; 550 5.1.1 user unknown'

echo "M2b: ingest a VERP DSN; expect dsn_messages row (recipient decoded) + suppression"
resp=$(curl -fsS -X POST "$IRIS/api/v1/dsn-messages/ingest" -H 'Content-Type: application/json' \
  -d "$(python3 -c 'import json,sys;print(json.dumps({"verp":sys.argv[1],"raw":sys.argv[2]}))' "$VERP" "$RAW")")
echo "  ingest response: $resp"
printf '%s' "$resp" | python3 -c '
import sys,json
d=json.load(sys.stdin)
assert d.get("recipient")=="'"$RCPT"'", ("VERP decode",d)
assert d.get("classification")=="BadMailbox", ("classification",d)
assert d.get("suppressed") is True, ("suppressed",d)
print("  ok: VERP-decoded recipient="+d["recipient"]+", classification="+d["classification"]+", suppressed")
'

# dsn_messages row recorded (with the VERP return-path + decoded recipient).
for _ in $(seq 1 10); do
  if iris_get "dsn-messages" 2>/dev/null | grep -q "$RCPT"; then
    echo "  ok: dsn_messages row recorded for $RCPT"; break
  fi
  sleep 1
done
iris_get "dsn-messages" 2>/dev/null | python3 -c "
import sys,json
rows=json.load(sys.stdin)['data']
row=next((r for r in rows if r.get('recipient')=='$RCPT'), None)
assert row, 'no dsn_messages row for $RCPT'
assert row.get('verp')=='$VERP', ('verp mismatch', row)
assert row.get('classification')=='BadMailbox', ('classification', row)
print('  ok: dsn_messages verp='+str(row['verp'])+' classification='+str(row['classification']))
"

# Auto-suppression (DSN path writes through the Postgres suppression repo).
for _ in $(seq 1 10); do
  if iris_get "suppressions" 2>/dev/null | grep -q "$RCPT"; then
    echo "  ok: $RCPT auto-suppressed (dsn:BadMailbox)"
    echo "M2b PASS"; exit 0
  fi
  sleep 1
done
echo "  FAIL: $RCPT was not auto-suppressed" >&2
exit 1
