#!/usr/bin/env bash
# M1 — routing selects the right VMTA (EHLO oracle) + weighted pool distribution.
set -euo pipefail
source "$(dirname "$0")/lib.sh"

echo "M1a: X-Mail-Class=transactional -> v-transactional egress"
sink_reset
inject transactional user@sink.test --subject "m1a"
wait_for_messages 1
assert_last_field ehlo "v-transactional.egress.test"

echo "M1b: weighted bulk pool (v-bulk:3 / v-transactional:1) over 24 injections"
sink_reset
for i in $(seq 1 24); do inject bulk "user$i@sink.test" --subject "m1b-$i"; done
wait_for_messages 24
# Expect roughly 3:1 toward v-bulk; assert v-bulk is the majority (loose bound,
# since weighting is probabilistic).
BULK=$(sink_messages | python3 -c 'import sys,json;m=json.load(sys.stdin);print(sum(1 for x in m if x["ehlo"]=="v-bulk.egress.test"))')
echo "  v-bulk carried $BULK / 24"
if [ "$BULK" -ge 14 ]; then echo "  ok: v-bulk is the weighted majority"; else
  echo "  FAIL: expected v-bulk majority (>=14), got $BULK" >&2; exit 1; fi

echo "M1 PASS"
