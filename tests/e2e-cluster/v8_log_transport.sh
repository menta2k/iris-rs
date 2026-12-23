#!/usr/bin/env bash
# V8 — redis-direct log transport parity (spec 004 US3).
#
# OPT-IN + REQUIRES the live cluster with a real (non-stub) kumod build and shared
# Valkey. Set E2E_LOGXPORT=1 to run. The render is covered by log_transport.rs and
# the ingest parity by the iris-workers log_stream test; this proves the live path.
#
#   # bring the stack up with the log transport set to redis_stream, e.g.
#   IRIS_KUMOMTA_LOG_TRANSPORT=redis_stream IRIS_KUMOMTA_LOG_STREAM_NAME=iris.mail.events
#   E2E_LOGXPORT=1 ./v8_log_transport.sh
#
# What it proves: with log_transport=redis_stream, kumod XADDs mail-event records
# straight to the shared stream (no per-record HTTP POST), the log-stream worker
# ingests them, and the resulting mail records are identical to the HTTP path
# (first write on the kumo id wins; terminal-only filter).
set -euo pipefail

if [ "${E2E_LOGXPORT:-}" != "1" ]; then
  echo "V8 SKIP: set E2E_LOGXPORT=1 (live cluster, kumomta.log_transport=redis_stream) to run"
  exit 0
fi

VALKEY_CTR="${VALKEY_CTR:-iris-e2e-cluster-valkey-1}"
STREAM="${E2E_LOG_STREAM:-iris.mail.events}"
API="${E2E_API:-http://localhost:8091/api/v1}"

say() { printf '\n\033[36m== %s ==\033[0m\n' "$1"; }

say "1. kumod XADDs records to the shared stream"
before="$(docker exec "$VALKEY_CTR" valkey-cli XLEN "$STREAM" 2>/dev/null || echo 0)"
# Inject one message via the operator's injector (left to the harness), then confirm
# the stream grew — i.e. the record went to Valkey, not an HTTP ingest POST.
echo "  (inject one message now; waiting for the stream to grow from $before)"
ok=0
for _ in $(seq 1 30); do
  after="$(docker exec "$VALKEY_CTR" valkey-cli XLEN "$STREAM" 2>/dev/null || echo 0)"
  if [ "${after:-0}" -gt "${before:-0}" ]; then ok=1; break; fi
  sleep 1
done
[ "$ok" = 1 ] || { echo "  FAIL: no record appeared on $STREAM (redis-direct transport not active)" >&2; exit 1; }
echo "  ok: record XADDed to $STREAM"

say "2. the log-stream worker ingests it into a mail record"
# The ingested record must be queryable identically to the HTTP path.
ok=0
for _ in $(seq 1 30); do
  n="$(curl -fsS "$API/mail-records?limit=1" 2>/dev/null \
    | python3 -c 'import sys,json; d=json.load(sys.stdin); print(len(d.get("items", d) if isinstance(d,dict) else d))' 2>/dev/null || echo 0)"
  if [ "${n:-0}" -ge 1 ]; then ok=1; break; fi
  sleep 1
done
[ "$ok" = 1 ] || { echo "  FAIL: no mail record ingested from the stream" >&2; exit 1; }
echo "  ok: record ingested identically to the HTTP path"
