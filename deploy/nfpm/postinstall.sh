#!/bin/sh
set -e
chown -R iris:iris /etc/iris 2>/dev/null || true
if command -v systemctl >/dev/null 2>&1; then
    systemctl daemon-reload || true
    echo "iris installed. Edit /etc/iris/iris.yaml, then: systemctl enable --now iris"
fi
