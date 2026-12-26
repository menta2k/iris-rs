#!/usr/bin/env bash
# M3 — FBL/ARF: a feedback-loop complaint (RFC 5965 ARF) is parsed, recorded in
# feedback_reports, and the complainant auto-suppressed (gated per loop
# verification). The FBL mail transport posts the raw report to iris's FBL
# ingest endpoint; here we post it directly to exercise that pipeline.
set -euo pipefail
source "$(dirname "$0")/lib.sh"

COMPLAINANT="angry-user@subscriber.test"
echo "M3: ingest an ARF complaint naming $COMPLAINANT; expect a report + suppression"

# A verified loop for the complainant's domain: by default the global settings
# let only verified loops suppress (spec 009).
LOOP=$(curl -fsS -X POST "$IRIS/api/v1/feedback-loops" -H 'Content-Type: application/json' \
  -d '{"domain":"subscriber.test","endpoint":"fbl@fbl.test","require_verification":true}' |
  python3 -c 'import sys,json; d=json.load(sys.stdin); print(d.get("id") or d["data"]["id"])')
curl -fsS -X POST "$IRIS/api/v1/feedback-loops/$LOOP/verify" >/dev/null

# RFC 5965 multipart/report with a message/feedback-report part.
ARF=$(cat <<EOF
From: complaints@provider.test
To: fbl@fbl.test
Subject: complaint
Content-Type: multipart/report; report-type=feedback-report; boundary="b"

--b
Content-Type: text/plain

This is an email abuse report for a message received from subscriber.test.

--b
Content-Type: message/feedback-report

Feedback-Type: abuse
User-Agent: SomeFBL/1.0
Version: 1
Original-Rcpt-To: $COMPLAINANT
Arrival-Date: Mon, 22 Dec 2026 10:00:00 +0000

--b
Content-Type: message/rfc822

From: newsletter@sender.test
To: $COMPLAINANT
Subject: deal of the day

--b--
EOF
)

resp=$(curl -fsS -X POST "$IRIS/api/v1/feedback-reports/ingest" \
  -H 'Content-Type: text/plain' --data-binary "$ARF")
echo "  ingest response: $resp"
printf '%s' "$resp" | python3 -c '
import sys,json
d=json.load(sys.stdin)
assert d.get("original_rcpt")=="'"$COMPLAINANT"'", d
assert d.get("suppressed") is True, d
print("  ok: parsed + suppressed=true, original_rcpt="+d["original_rcpt"])
'

# feedback_reports row for the complainant.
for _ in $(seq 1 10); do
  if iris_get "feedback-reports" 2>/dev/null | grep -q "$COMPLAINANT"; then
    echo "  ok: feedback_reports row recorded for $COMPLAINANT"; break
  fi
  sleep 1
done
iris_get "feedback-reports" 2>/dev/null | grep -q "$COMPLAINANT" || {
  echo "  FAIL: no feedback_reports row for $COMPLAINANT" >&2; exit 1; }

# Auto-suppression (FBL path writes through the Postgres suppression repo).
for _ in $(seq 1 10); do
  if iris_get "suppressions" 2>/dev/null | grep -q "$COMPLAINANT"; then
    echo "  ok: $COMPLAINANT auto-suppressed (fbl-complaint)"
    echo "M3 PASS"; exit 0
  fi
  sleep 1
done
echo "  FAIL: $COMPLAINANT was not auto-suppressed" >&2
exit 1
