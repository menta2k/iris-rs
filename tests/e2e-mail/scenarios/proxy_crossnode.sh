#!/usr/bin/env bash
# Headline — cross-node kumo-proxy egress.
#
# The v-shared VMTA has proxy_server = proxy-2:5000. When kumod-1 egresses a
# message assigned to v-shared, it must route the SMTP connection through node
# B's kumo-proxy (10.70.0.42). The sink therefore sees the connection arriving
# from 10.70.0.42 — not from kumod-1 (10.70.0.31). That source-IP difference is
# the proof the mail physically left the cluster via the OTHER node.
set -euo pipefail
source "$(dirname "$0")/lib.sh"

echo "cross-node: X-Mail-Class=shared -> egress via proxy-2 (10.70.0.42)"
sink_reset
inject shared user@sink.test --subject "crossnode"
wait_for_messages 1
assert_last_field ehlo "v-shared.egress.test"
assert_last_field peer_ip "10.70.0.42"

echo "cross-node PASS"
