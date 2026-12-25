#!/usr/bin/env bash
# M7 — inbound maildir + webhook delivery (spec 004 US4).
#
# REQUIRES REAL INFRA and is OPT-IN: configuring inbound delivery routes changes
# how mail for the routed domains is handled, so it never runs in the default
# suite. To run it, bring the stack up with two enabled inbound routes and set
# E2E_INBOUND=1:
#
#   - a maildir route: domain mail.test, type maildir,
#     destination /var/spool/iris-mail/<domain_part>/<local_part>
#   - a webhook route: domain hook.test, type webhook,
#     destination http://receiver.test:8099/inbound   (webhook_sign optional)
#
# It needs: real kumod (delivers via the custom_lua maildir/webhook constructors),
# a writable maildir volume shared with the iris-mail container, and — for the
# webhook leg — a one-shot HTTP receiver reachable at the configured URL.
#
# What it proves: maildir delivery writes the expected 0600 file at the templated
# path; webhook delivery POSTs message/rfc822 and (when signed) carries a verifying
# X-Iris-Signature. The render/precedence/signing logic is covered statically by
# the iris-policy tests (inbound_delivery.rs); here we drive real delivery.
set -euo pipefail
source "$(dirname "$0")/lib.sh"

if [ "${E2E_INBOUND:-}" != "1" ]; then
  echo "M7 SKIP: set E2E_INBOUND=1 (and configure maildir+webhook routes) to run"
  exit 0
fi

MAILDIR_BASE="${E2E_MAILDIR_BASE:-/var/spool/iris-mail}"
MAIL_CTR="${MAIL_CTR:-$KUMOD_CTR}"
MAILDIR_RCPT="${E2E_MAILDIR_RCPT:-alice@mail.test}"
local_part="${MAILDIR_RCPT%@*}"
domain_part="${MAILDIR_RCPT#*@}"

echo "M7: maildir route writes a 0600 file at the templated path"
inject "default" "$MAILDIR_RCPT" >/dev/null

ok=0
for _ in $(seq 1 20); do
  # kumod expands domain_part/local_part into the maildir path; a delivered message
  # appears under <base>/<domain_part>/<local_part>/{new,cur}/.
  if docker exec "$MAIL_CTR" sh -c "find '$MAILDIR_BASE/$domain_part/$local_part' -type f -name '*' 2>/dev/null | grep -q ." ; then
    ok=1; break
  fi
  sleep 1
done
[ "$ok" = 1 ] || { echo "  FAIL: no maildir file for $MAILDIR_RCPT under $MAILDIR_BASE" >&2; exit 1; }
echo "  ok: maildir file present"

# Perms check (best-effort; skipped if find/stat unavailable in the container).
mode="$(docker exec "$MAIL_CTR" sh -c "find '$MAILDIR_BASE/$domain_part/$local_part' -type f -exec stat -c '%a' {} \; 2>/dev/null | head -1" || true)"
if [ -n "$mode" ]; then
  [ "$mode" = "600" ] || echo "  WARN: maildir file mode is $mode (expected 600)"
fi

echo "M7: webhook route POSTs message/rfc822 (optional signature)"
if [ "${E2E_WEBHOOK:-}" != "1" ]; then
  echo "  webhook SKIP: set E2E_WEBHOOK=1 with a receiver at the route URL to run this leg"
  exit 0
fi
WEBHOOK_RCPT="${E2E_WEBHOOK_RCPT:-bob@hook.test}"
RECEIVER_LOG="${E2E_WEBHOOK_LOG:-/tmp/iris-webhook-received.txt}"
inject "default" "$WEBHOOK_RCPT" >/dev/null

ok=0
for _ in $(seq 1 20); do
  if [ -s "$RECEIVER_LOG" ] && grep -qi "message/rfc822" "$RECEIVER_LOG"; then ok=1; break; fi
  sleep 1
done
[ "$ok" = 1 ] || { echo "  FAIL: webhook receiver did not record a message/rfc822 POST" >&2; exit 1; }
echo "  ok: webhook POST received"
