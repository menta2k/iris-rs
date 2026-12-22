#!/usr/bin/env bash
# Seed iris-1 with the routing config the scenarios need, then apply it so
# kumod-1 gets a real generated policy. Uses dev-bypass (no login).
#
#   IRIS=http://localhost:8080 ./seed/seed.sh
set -euo pipefail

IRIS="${IRIS:-http://localhost:8080}"
API="$IRIS/api/v1"

jqr() { python3 -c 'import sys,json; print(json.load(sys.stdin)["data"]["id"])'; }
post() { curl -fsS -X POST "$API/$1" -H 'Content-Type: application/json' -d "$2"; }

echo "waiting for iris at $IRIS ..."
for _ in $(seq 1 60); do
  curl -fsS "$IRIS/healthz" >/dev/null 2>&1 && break || sleep 2
done

# --- submission listener (so kumod accepts the injector on :2525) ---
post listeners '{
  "name":"submission","kind":"smtp","bind":"0.0.0.0","port":2525,
  "relay_allowlist":["0.0.0.0/0"],"role":"submission","tls_mode":"disabled","enabled":true
}' >/dev/null
echo "listener: submission :2525"

# --- VMTAs ---
# Direct VMTAs bind the kumod host IP; the sink distinguishes them by EHLO.
VT=$(post vmtas '{"name":"v-transactional","ip_address":"10.70.0.31","ehlo_domain":"v-transactional.egress.test"}' | jqr)
VB=$(post vmtas '{"name":"v-bulk","ip_address":"10.70.0.31","ehlo_domain":"v-bulk.egress.test"}' | jqr)
# Cross-node VMTA: egress through node B's kumo-proxy (proxy-2). ip_address is
# proxy-2's own IP so the SOCKS5 source bind succeeds there; the sink then sees
# 10.70.0.42 as the source — proof the mail left via the other node.
VS=$(post vmtas '{"name":"v-shared","ip_address":"10.70.0.42","ehlo_domain":"v-shared.egress.test","proxy_server":"10.70.0.42:5000"}' | jqr)
echo "vmtas: transactional=$VT bulk=$VB shared(cross-node)=$VS"

# --- pools ---
PT=$(post vmta-groups "{\"name\":\"transactional\",\"members\":[{\"vmta_id\":\"$VT\",\"weight\":1}]}" | jqr)
PB=$(post vmta-groups "{\"name\":\"bulk\",\"members\":[{\"vmta_id\":\"$VB\",\"weight\":3},{\"vmta_id\":\"$VT\",\"weight\":1}]}" | jqr)
PS=$(post vmta-groups "{\"name\":\"shared\",\"members\":[{\"vmta_id\":\"$VS\",\"weight\":1}]}" | jqr)
echo "pools: transactional=$PT bulk=$PB shared=$PS"

# --- routing rules: X-Mail-Class header selects the pool ---
post routing-rules '{"priority":10,"match_header":"X-Mail-Class","match_conditions":{"equals":"transactional"},"egress_pool":"transactional"}' >/dev/null
post routing-rules '{"priority":20,"match_header":"X-Mail-Class","match_conditions":{"equals":"bulk"},"egress_pool":"bulk"}' >/dev/null
post routing-rules '{"priority":30,"match_header":"X-Mail-Class","match_conditions":{"equals":"shared"},"egress_pool":"shared"}' >/dev/null
echo "routing-rules: transactional|bulk|shared by X-Mail-Class"

# --- apply: iris renders + writes /policy/iris_generated.lua + reload/restart ---
echo "applying config ..."
post kumo-config/apply '{}'
echo
echo "seed complete; kumod-1 should now load the generated policy."
