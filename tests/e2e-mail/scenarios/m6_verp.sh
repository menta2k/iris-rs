#!/usr/bin/env bash
# M6 — HMAC VERP bounce round-trip + forgery rejection (spec 004 US1).
#
# REQUIRES REAL INFRA, and is OPT-IN so it never perturbs the default suite:
# enabling VERP rewrites every outbound sender and claims the bounce domain, which
# would change M1/M2 assertions. To run it, bring the stack up with VERP enabled
# on the iris container and set E2E_VERP=1:
#
#   IRIS_VERP_ENABLED=true IRIS_VERP_DEFAULT_BOUNCE_DOMAIN=bounce.test \
#   IRIS_VERP_SECRET=e2e-verp-secret IRIS_VERP_HMAC_LEN=16   (in compose env)
#   E2E_VERP=1 VERP_SECRET=e2e-verp-secret ./run.sh --no-up
#
# It needs: the iris `dsn` worker running (spawned at startup), real Valkey (the
# iris.dsn.events stream + suppression cache), and real Postgres (suppression repo).
#
# What it proves end-to-end, WITHOUT a live external receiver: a genuine async
# bounce — one whose VERP return-path verifies against the server secret — lands on
# the iris.dsn.events stream (where the generated policy's DSN catcher XADDs it),
# is correlated to the recipient of the original message in Mail Logs, and
# auto-suppresses that recipient, whoever the bounce itself names; while a FORGED
# return-path (wrong HMAC) is recorded but never suppresses anyone (SC-002). The
# kumod-side set_sender rewrite + bounce-domain capture are covered statically by
# validate_policy.sh; here we drive the stream the catcher feeds.
set -euo pipefail
source "$(dirname "$0")/lib.sh"

if [ "${E2E_VERP:-}" != "1" ]; then
  echo "M6 SKIP: set E2E_VERP=1 (and bring the stack up with IRIS_VERP_* enabled) to run"
  exit 0
fi

SECRET="${VERP_SECRET:-e2e-verp-secret}"
BOUNCE_DOMAIN="${VERP_BOUNCE_DOMAIN:-bounce.test}"
HMAC_LEN="${VERP_HMAC_LEN:-16}"
STREAM="iris.dsn.events"

# Build a VERP return-path for a message id. authentic=1 → correct HMAC; else a
# tampered authenticator of the same length.
verp_for() {
  local mid="$1" authentic="$2"
  python3 - "$SECRET" "$mid" "$HMAC_LEN" "$BOUNCE_DOMAIN" "$authentic" <<'PY'
import hmac, hashlib, sys
secret, mid, n, domain, authentic = sys.argv[1], sys.argv[2], int(sys.argv[3]), sys.argv[4], sys.argv[5]
mac = hmac.new(secret.encode(), mid.encode(), hashlib.sha256).hexdigest()[:n]
if authentic != "1":
    mac = ("0" * len(mac))  # same length, wrong value
print(f"b+{mac}.{mid}@{domain}")
PY
}

dsn_raw() {  # dsn_raw <failed-recipient>
  printf 'Reporting-MTA: dns; mx.sink.test\nFinal-Recipient: rfc822; %s\nAction: failed\nStatus: 5.1.1\nDiagnostic-Code: smtp; 550 5.1.1 user unknown\n' "$1"
}

xadd() {  # xadd <verp> <raw>
  docker exec "$VALKEY_CTR" valkey-cli XADD "$STREAM" '*' verp "$1" raw "$2" >/dev/null
}

log_sent() {  # log_sent <message-id> <recipient>: the delivery record of the original
  docker exec "$VALKEY_CTR" valkey-cli XADD iris.mail.events '*' record \
    "{\"type\":\"Delivery\",\"id\":\"$1\",\"recipient\":\"$2\"}" >/dev/null
}

suppressed_pg() { iris_get "suppressions" 2>/dev/null | grep -q "$1"; }

GOOD_RCPT="victim@sink.test"
FORGED_RCPT="phantom@sink.test"
NAMED_RCPT="bystander@sink.test"

echo "M6: authentic VERP bounce must auto-suppress its recipient"
GOOD_VERP="$(verp_for "e2e-verp-good" 1)"
echo "  authentic return-path: $GOOD_VERP"
log_sent "e2e-verp-good" "$GOOD_RCPT"
# The body names somebody else, as a forger would.
xadd "$GOOD_VERP" "$(dsn_raw "$NAMED_RCPT")"

ok=0
for _ in $(seq 1 20); do
  if suppressed_pg "$GOOD_RCPT"; then echo "  ok: $GOOD_RCPT auto-suppressed"; ok=1; break; fi
  sleep 1
done
[ "$ok" = 1 ] || { echo "  FAIL: authentic bounce did not suppress $GOOD_RCPT" >&2; exit 1; }

if suppressed_pg "$NAMED_RCPT"; then
  echo "  FAIL: the address named in the bounce was suppressed" >&2; exit 1
fi
echo "  ok: the address named in the bounce is not trusted"

echo "M6: forged VERP bounce must NOT suppress (SC-002)"
FORGED_VERP="$(verp_for "e2e-verp-forged" 0)"
echo "  forged return-path: $FORGED_VERP"
xadd "$FORGED_VERP" "$(dsn_raw "$FORGED_RCPT")"

# Give the worker time to process + persist, then assert the forged recipient is
# NOT suppressed. (It IS still recorded as a dsn row for audit.)
sleep 6
if suppressed_pg "$FORGED_RCPT"; then
  echo "  FAIL: forged VERP suppressed $FORGED_RCPT — SC-002 violated" >&2
  exit 1
fi
echo "  ok: forged bounce did not suppress $FORGED_RCPT (SC-002 holds)"
echo "M6 PASS"
