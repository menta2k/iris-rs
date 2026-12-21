#!/bin/sh
set -e
# Create the service account if absent.
if ! id iris >/dev/null 2>&1; then
    useradd --system --home /var/lib/iris --shell /usr/sbin/nologin iris || true
fi
