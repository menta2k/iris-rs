#!/usr/bin/env bash
# M4b — require-TLS: a per-domain TLS policy of 'required' makes kumod demand
# STARTTLS for that destination. The sink speaks plain SMTP (no STARTTLS), so
# delivery MUST NOT happen — hard proof is the sink staying empty. Restores the
# policy to opportunistic afterwards so other scenarios keep delivering.
set -euo pipefail
source "$(dirname "$0")/lib.sh"

# TLS policy modes are iris vocab: require|relax|disable.
tls_set() {
  curl -fsS -X POST "$IRIS/api/v1/tls-policies" -H 'Content-Type: application/json' \
    -d "{\"domain\":\"sink.test\",\"mode\":\"$1\"}" >/dev/null
}
apply() { curl -fsS -X POST "$IRIS/api/v1/kumo-config/apply" -H 'Content-Type: application/json' -d '{}' >/dev/null; }

# Reset sink.test to a cleartext-friendly mode so other scenarios keep
# delivering (there is no TLS-policy delete route; 'disable' turns TLS off).
restore() { tls_set disable || true; apply || true; sleep 8; }
trap restore EXIT

# kumod reloads the config written by apply via its config-epoch task, which
# logs a change. Wait for the count to rise past a baseline taken before apply.
reload_count() { docker logs iris-e2e-mail-kumod-1-1 2>&1 | grep -c 'config change detected' || true; }

RCPT="secure@sink.test"
echo "M4b: require TLS to sink.test; cleartext-only sink must receive nothing"
before=$(reload_count)
tls_set require
apply
for _ in $(seq 1 25); do [ "$(reload_count)" -gt "$before" ] && break; sleep 1; done
sleep 2

sink_reset
inject transactional "$RCPT" --subject m4b || true  # reception is accepted; egress is what's gated

echo "  waiting 15s to prove $RCPT is never delivered under require-TLS ..."
delivered=0
for _ in $(seq 1 15); do
  n=$(curl -fsS "$SINK_CTRL/messages" | python3 -c 'import sys,json;print(len(json.load(sys.stdin)))')
  if [ "$n" -gt 0 ]; then delivered=1; break; fi
  sleep 1
done

if [ "$delivered" -eq 0 ]; then
  echo "  ok: sink empty — cleartext delivery blocked by require-TLS"
  echo "M4b PASS"
else
  echo "  FAIL: sink received a message despite require-TLS" >&2
  exit 1
fi
