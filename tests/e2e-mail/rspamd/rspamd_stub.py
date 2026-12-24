#!/usr/bin/env python3
"""Fake rspamd for the iris-rs mail-routing e2e harness.

kumod's rspamd integration POSTs the message to `/checkv2` and acts on the JSON
verdict. This stub returns a programmable verdict so a scenario can drive the
"no action" (deliver), "add header", and "reject" paths deterministically,
without a real rspamd/spam corpus.

HTTP (port $RSPAMD_PORT, default 11333):
  POST /checkv2   -> the current verdict as rspamd-shaped JSON
  GET  /healthz   -> {"status":"ok"}
  POST /verdict   -> set the verdict: {"action":"reject"|"add header"|"no action",
                      "score": 9.9, "symbol": "E2E_TEST"}
  POST /reset     -> back to the default "no action" verdict

Verdict JSON mirrors rspamd's /checkv2 response shape (action/score/required_score
/symbols) so kumod's parser accepts it.
"""

import json
import os
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

_LOCK = threading.Lock()
_DEFAULT = {"action": "no action", "score": 0.0, "symbol": "E2E_HAM"}
_VERDICT = dict(_DEFAULT)


def _response_body() -> bytes:
    with _LOCK:
        v = dict(_VERDICT)
    payload = {
        "is_skipped": False,
        "score": v["score"],
        "required_score": 15.0,
        "action": v["action"],
        "symbols": {
            v["symbol"]: {"name": v["symbol"], "score": v["score"], "options": []}
        },
        "messages": {},
        "message-id": "iris-e2e",
    }
    return json.dumps(payload).encode()


class _Handler(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def _json(self, code: int, body: bytes) -> None:
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        if self.path == "/healthz":
            self._json(200, b'{"status":"ok"}')
        else:
            self._json(404, b'{"error":"not found"}')

    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0") or "0")
        raw = self.rfile.read(length) if length else b""
        if self.path == "/checkv2":
            self._json(200, _response_body())
        elif self.path == "/verdict":
            try:
                v = json.loads(raw or b"{}")
            except ValueError:
                self._json(400, b'{"error":"bad json"}')
                return
            with _LOCK:
                _VERDICT.update(
                    {
                        "action": v.get("action", "no action"),
                        "score": float(v.get("score", 0.0)),
                        "symbol": v.get("symbol", "E2E_TEST"),
                    }
                )
            self._json(200, b'{"status":"set"}')
        elif self.path == "/reset":
            with _LOCK:
                _VERDICT.clear()
                _VERDICT.update(_DEFAULT)
            self._json(200, b'{"status":"reset"}')
        else:
            self._json(404, b'{"error":"not found"}')


def main() -> None:
    port = int(os.environ.get("RSPAMD_PORT", "11333"))
    print(f"rspamd-stub: :{port}", flush=True)
    ThreadingHTTPServer(("0.0.0.0", port), _Handler).serve_forever()


if __name__ == "__main__":
    main()
