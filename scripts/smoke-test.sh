#!/usr/bin/env bash
# T124 — smoke test: drive the quickstart scenarios against a running stub-mode
# instance. Exercises auth, outbound config + policy apply, deliverability,
# inbound, monitoring, operations, and injection. Non-destructive to storage
# beyond the resources it creates.
#
# Usage:
#   BASE=http://localhost:8080 ADMIN_EMAIL=admin@example.com \
#   ADMIN_PASSWORD=a-long-dev-password ./scripts/smoke-test.sh
set -euo pipefail

BASE="${BASE:-http://localhost:8080}"
API="$BASE/api/v1"
ADMIN_EMAIL="${ADMIN_EMAIL:-admin@example.com}"
ADMIN_PASSWORD="${ADMIN_PASSWORD:-a-long-dev-password}"

pass=0
fail=0

req() { # method path [json]
  local method="$1" path="$2" body="${3:-}"
  if [ -n "$body" ]; then
    curl -sS -o /tmp/iris_smoke_body -w '%{http_code}' -X "$method" "$API$path" \
      -H 'content-type: application/json' \
      ${TOKEN:+-H "authorization: Bearer $TOKEN"} \
      --data "$body"
  else
    curl -sS -o /tmp/iris_smoke_body -w '%{http_code}' -X "$method" "$API$path" \
      ${TOKEN:+-H "authorization: Bearer $TOKEN"}
  fi
}

check() { # description expected-status method path [json]
  local desc="$1" want="$2" method="$3" path="$4" body="${5:-}"
  local got
  got="$(req "$method" "$path" "$body")"
  if [ "$got" = "$want" ]; then
    echo "  ok   $desc ($got)"
    pass=$((pass + 1))
  else
    echo "  FAIL $desc (want $want, got $got): $(cat /tmp/iris_smoke_body)"
    fail=$((fail + 1))
  fi
}

echo "== iris-rs smoke test against $BASE =="

# 1. Auth.
echo "[auth]"
login_status="$(req POST /auth/login "{\"email\":\"$ADMIN_EMAIL\",\"password\":\"$ADMIN_PASSWORD\"}")"
if [ "$login_status" != "200" ]; then
  echo "  FAIL login ($login_status): $(cat /tmp/iris_smoke_body)"; exit 1
fi
TOKEN="$(sed -n 's/.*"token":"\([^"]*\)".*/\1/p' /tmp/iris_smoke_body)"
if [ -z "$TOKEN" ]; then echo "  note: login returned no token (MFA may be required)"; fi
echo "  ok   login (200)"
pass=$((pass + 1))

# 2. Outbound + policy preview.
echo "[outbound + policy]"
check "create listener" 201 POST /listeners '{"name":"smoke-mx","kind":"inbound-mx","bind":"0.0.0.0","port":2526}'
check "preview policy"  200 GET  /kumo-config/preview

# 3. Deliverability.
echo "[deliverability]"
check "create suppression" 201 POST /suppressions '{"address":"smoke@example.com","reason":"smoke"}'
check "domain readiness"   200 POST /domain-check '{"domain":"example.com","selector":"default"}'

# 4. Inbound.
echo "[inbound]"
check "create inbound route" 201 POST /inbound-routes '{"domain":"smoke.example.com","kind":"maildir"}'

# 5. Monitoring.
echo "[monitoring]"
check "create mailbox account" 201 POST /monitoring/accounts '{"provider":"gmail","host":"imap.gmail.com","username":"smoke@example.com","password":"x"}'

# 6. Operations.
echo "[operations]"
check "dashboard summary" 200 GET  /dashboard/summary
check "global settings"   200 GET  /global-settings
check "diagnose"          200 POST /tools/diagnose '{"sender":"news@example.com"}'

# 7. Injection.
echo "[injection]"
check "create injection credential" 201 POST /injection-credentials '{"name":"smoke","username":"smoke-ga","password":"pw","max_recipients":5}'
unset TOKEN
check "inject accepted" 202 POST /inject '{"username":"smoke-ga","password":"pw","recipients":["a@x.com"]}'

echo
echo "== $pass passed, $fail failed =="
[ "$fail" -eq 0 ]
