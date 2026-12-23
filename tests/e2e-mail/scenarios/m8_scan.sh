#!/usr/bin/env bash
# M8 — rspamd scan enrichment + strict fail-open (spec 004 US5).
#
# REQUIRES REAL INFRA and is OPT-IN. To run it, bring the stack up with a scanning
# inbound route (spam_scan=tag), rspamd enrichment on, and set E2E_SCAN=1:
#
#   IRIS_RSPAMD_STUB=false IRIS_RSPAMD_BASE_URL=http://rspamd.test:11333 \
#   IRIS_RSPAMD_ADD_HEADERS=true IRIS_RSPAMD_RESULT_STREAM=iris.rspamd.results
#   E2E_SCAN=1 ./run.sh --no-up
#
# It needs: real kumod, a reachable rspamd (/checkv2), and real Valkey (the result
# stream). The verdict→header/result-row mapping is covered by the iris-rspamd unit
# tests (enrichment.rs) and the render by scan_enrichment.rs; here we drive a real
# scan and a real scanner outage.
set -euo pipefail
source "$(dirname "$0")/lib.sh"

if [ "${E2E_SCAN:-}" != "1" ]; then
  echo "M8 SKIP: set E2E_SCAN=1 (scanning route + rspamd enrichment on) to run"
  exit 0
fi

RESULT_STREAM="${E2E_RESULT_STREAM:-iris.rspamd.results}"
SCAN_RCPT="${E2E_SCAN_RCPT:-scan@mail.test}"

echo "M8: a scan streams one result row to $RESULT_STREAM"
before="$(docker exec "$VALKEY_CTR" valkey-cli XLEN "$RESULT_STREAM" 2>/dev/null || echo 0)"
inject "default" "$SCAN_RCPT" >/dev/null

ok=0
for _ in $(seq 1 20); do
  after="$(docker exec "$VALKEY_CTR" valkey-cli XLEN "$RESULT_STREAM" 2>/dev/null || echo 0)"
  if [ "${after:-0}" -gt "${before:-0}" ]; then ok=1; break; fi
  sleep 1
done
[ "$ok" = 1 ] || { echo "  FAIL: no result row appeared on $RESULT_STREAM" >&2; exit 1; }
echo "  ok: result row streamed"

# The row shape is {msgid, action, score, symbols, reason}.
last="$(docker exec "$VALKEY_CTR" valkey-cli XREVRANGE "$RESULT_STREAM" + - COUNT 1 2>/dev/null || true)"
for f in msgid action score symbols reason; do
  echo "$last" | grep -q "$f" || { echo "  FAIL: result row missing field '$f'" >&2; exit 1; }
done
echo "  ok: result row has the expected fields"

echo "M8: strict fail-open — a scanner outage must NOT block delivery"
if [ "${E2E_SCAN_FAILOPEN:-}" != "1" ]; then
  echo "  fail-open SKIP: set E2E_SCAN_FAILOPEN=1 (rspamd unreachable) to run this leg"
  exit 0
fi
# With rspamd unreachable, the message must still be delivered (the scan returns a
# benign verdict rather than rejecting).
sink_reset
inject "default" "$SCAN_RCPT" >/dev/null
wait_for_messages 1 || { echo "  FAIL: message was NOT delivered while rspamd was down (not fail-open)" >&2; exit 1; }
echo "  ok: message delivered despite scanner outage"
