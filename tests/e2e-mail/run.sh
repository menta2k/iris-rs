#!/usr/bin/env bash
# Bring up the mail-routing stack, seed iris, run the scenarios.
#   ./run.sh            # up + seed + all scenarios
#   ./run.sh --no-up    # assume the stack is already up
set -euo pipefail
cd "$(dirname "$0")"

COMPOSE="docker compose -f docker-compose.mail.yml"

if [ "${1:-}" != "--no-up" ]; then
  echo "== bringing up stack =="
  $COMPOSE up -d --build
fi

echo "== seeding iris =="
IRIS="${IRIS:-http://localhost:8080}" ./seed/seed.sh

echo "== waiting for kumod-1 to load policy =="
sleep 8

rc=0
SCENARIOS="
  scenarios/validate_policy.sh
  scenarios/m1_routing.sh
  scenarios/m1c_sender_ip.sh
  scenarios/m2_bounce.sh
  scenarios/m2b_dsn.sh
  scenarios/m3_feedback.sh
  scenarios/m4_logging.sh
  scenarios/m4b_require_tls.sh
  scenarios/m5_rspamd.sh
  scenarios/m6_verp.sh
  scenarios/m7_inbound.sh
  scenarios/m8_scan.sh
  scenarios/proxy_crossnode.sh
"
for s in $SCENARIOS; do
  echo "== $s =="
  if bash "$s"; then echo "PASS $s"; else echo "FAIL $s"; rc=1; fi
done

echo "== done (rc=$rc) =="
exit $rc
