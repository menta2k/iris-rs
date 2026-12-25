#!/usr/bin/env python3
"""kumod-log -> Valkey-stream bridge for the mail-routing e2e harness.

kumod's generated policy (iris log hook) POSTs each log record as JSON to this
bridge. The bridge XADDs it to the `iris.mail.events` stream in the `record`
field — exactly the shape iris's log-stream worker consumes — so real kumod
delivery/bounce events flow into iris's ingest pipeline (mail_records, bounce
suppression, DSN).

In production iris would publish to Redis directly; here the bridge stands in
for that transport so the e2e exercises the real ingest path end-to-end.

Dependency-free: raw RESP XADD over a TCP socket (no redis client library).

  REDIS_HOST=valkey REDIS_PORT=6379 STREAM=iris.mail.events PORT=4242
"""

import json
import os
import socket
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

REDIS_HOST = os.environ.get("REDIS_HOST", "valkey")
REDIS_PORT = int(os.environ.get("REDIS_PORT", "6379"))
STREAM = os.environ.get("STREAM", "iris.mail.events")
PORT = int(os.environ.get("PORT", "4242"))
_LOCK = threading.Lock()


def _resp(*args: bytes) -> bytes:
    out = [b"*%d\r\n" % len(args)]
    for a in args:
        out.append(b"$%d\r\n" % len(a))
        out.append(a)
        out.append(b"\r\n")
    return b"".join(out)


def xadd(record_json: str) -> None:
    """XADD <stream> * record <json> over a short-lived RESP connection."""
    cmd = _resp(b"XADD", STREAM.encode(), b"*", b"record", record_json.encode())
    with _LOCK:
        with socket.create_connection((REDIS_HOST, REDIS_PORT), timeout=5) as s:
            s.sendall(cmd)
            reply = s.recv(4096)
    if reply[:1] == b"-":
        raise RuntimeError(f"redis error: {reply!r}")


class _Handler(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        if self.path == "/healthz":
            self.send_response(200)
            self.end_headers()
            self.wfile.write(b"ok")
        else:
            self.send_response(404)
            self.end_headers()

    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0") or "0")
        raw = self.rfile.read(length) if length else b""
        body = raw.decode("utf-8", "replace").strip()
        # kumod may send one record per request, or (with batching) several
        # JSON objects. Accept either a single object or newline-delimited.
        records = []
        try:
            parsed = json.loads(body)
            records = parsed if isinstance(parsed, list) else [parsed]
        except ValueError:
            records = [json.loads(line) for line in body.splitlines() if line.strip()]
        try:
            for rec in records:
                xadd(json.dumps(rec))
        except Exception as e:  # noqa: BLE001 - surface to kumod as non-200 so it retries
            self.send_response(500)
            self.end_headers()
            self.wfile.write(str(e).encode())
            return
        self.send_response(200)
        self.end_headers()
        self.wfile.write(b"ok")


def main() -> None:
    print(f"log-bridge: :{PORT} -> {REDIS_HOST}:{REDIS_PORT} stream {STREAM}", flush=True)
    ThreadingHTTPServer(("0.0.0.0", PORT), _Handler).serve_forever()


if __name__ == "__main__":
    main()
