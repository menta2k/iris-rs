#!/usr/bin/env python3
"""Capturing SMTP sink for the iris-rs mail-routing e2e harness.

A minimal, dependency-free SMTP server (Python stdlib only) that records every
delivered message and exposes an HTTP control API. It is the *routing oracle*:
for each delivery it records the EHLO the client announced and the peer source
IP of the connection — which together prove which VMTA / which cluster node
(via kumo-proxy) actually carried the mail.

SMTP (port $SINK_SMTP_PORT, default 25):
  Speaks just enough ESMTP to accept mail: EHLO/HELO, MAIL FROM, RCPT TO, DATA,
  RSET, QUIT, NOOP. Per-recipient behaviour can be programmed to return a 4xx/5xx
  at the RCPT or DATA stage (to drive bounce scenarios).

HTTP control (port $SINK_HTTP_PORT, default 8025):
  GET  /messages  -> JSON array of recorded messages (newest-last)
  GET  /webhooks  -> JSON array of received webhook POSTs (newest-last), each
                     {headers: {lowercased}, body, status} — records every attempt
  GET  /healthz   -> "ok"
  POST /reset     -> clear recorded messages, webhooks, and programmed behaviours
  POST /behavior  -> {"recipient": "...", "stage": "rcpt"|"data",
                      "code": 550, "message": "5.1.1 no such user"}
  POST /webhook-behavior -> {"fail_first": N} : the next N webhook POSTs get 503
                     (records the attempt, then fails), the rest 200. Drives the
                     retry-on-non-2xx test.
  POST /webhook   -> the inbound-webhook delivery target. Records the POST (headers
                     + body) and returns 200, unless fail_first > 0 (then 503).

All addresses/domains used with this sink must be RFC 2606/5737 reserved.
"""

import asyncio
import json
import os
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

# Shared state (guarded by _LOCK): recorded messages + programmed per-recipient
# failure behaviours. Kept tiny and in-memory — the sink is reset between tests.
_LOCK = threading.Lock()
_MESSAGES: list[dict] = []
_BEHAVIORS: dict[str, dict] = {}  # recipient -> {stage, code, message}
_WEBHOOKS: list[dict] = []  # received webhook POSTs: {headers, body, status}
_WEBHOOK_FAIL_FIRST = [0]  # mutable cell: fail the next N webhook POSTs with 503
# Concurrency oracle (cluster connection-cap scenario, spec 005 T037): a high-water
# mark of simultaneously-open SMTP sessions. With a shared per-source connection
# limit N, this must stay <= N across ALL nodes; without sharing it would reach N
# per node. `_HOLD_MS` makes each DATA dwell so connections overlap long enough to
# observe — otherwise deliveries are too fast to ever be concurrent.
_ACTIVE = [0]
_MAX_CONCURRENT = [0]
_HOLD_MS = [0]


def _record(msg: dict) -> None:
    with _LOCK:
        _MESSAGES.append(msg)


def _behavior_for(recipient: str, stage: str):
    with _LOCK:
        b = _BEHAVIORS.get(recipient.lower())
    if b and b.get("stage", "rcpt") == stage:
        return b
    return None


class SmtpSession:
    """One SMTP conversation. Captures EHLO, envelope, DATA and the peer IP."""

    def __init__(self, reader, writer):
        self.reader = reader
        self.writer = writer
        peer = writer.get_extra_info("peername")
        self.peer_ip = peer[0] if peer else "unknown"
        self.ehlo = None
        self.mail_from = None
        self.rcpts: list[str] = []

    async def _send(self, line: str) -> None:
        self.writer.write((line + "\r\n").encode())
        await self.writer.drain()

    async def _read_line(self) -> str:
        data = await self.reader.readline()
        if not data:
            raise ConnectionError("client closed")
        return data.decode("utf-8", "replace").rstrip("\r\n")

    async def run(self) -> None:
        with _LOCK:
            _ACTIVE[0] += 1
            if _ACTIVE[0] > _MAX_CONCURRENT[0]:
                _MAX_CONCURRENT[0] = _ACTIVE[0]
        await self._send("220 sink.test ESMTP iris-e2e-sink")
        try:
            while True:
                line = await self._read_line()
                cmd = line.split(" ", 1)[0].upper()
                arg = line[len(cmd):].strip()
                if cmd in ("EHLO", "HELO"):
                    self.ehlo = arg
                    await self._send("250-sink.test")
                    await self._send("250 OK")
                elif cmd == "MAIL":
                    self.mail_from = _addr(arg)
                    await self._send("250 2.1.0 OK")
                elif cmd == "RCPT":
                    rcpt = _addr(arg)
                    b = _behavior_for(rcpt, "rcpt")
                    if b:
                        await self._send(f"{b['code']} {b.get('message', 'rejected')}")
                        continue
                    self.rcpts.append(rcpt)
                    await self._send("250 2.1.5 OK")
                elif cmd == "DATA":
                    if not self.rcpts:
                        await self._send("503 5.5.1 need RCPT")
                        continue
                    await self._handle_data()
                elif cmd == "RSET":
                    self.mail_from = None
                    self.rcpts = []
                    await self._send("250 2.0.0 OK")
                elif cmd == "NOOP":
                    await self._send("250 2.0.0 OK")
                elif cmd == "QUIT":
                    await self._send("221 2.0.0 bye")
                    break
                else:
                    await self._send("250 2.0.0 OK")
        except (ConnectionError, asyncio.IncompleteReadError):
            pass
        finally:
            with _LOCK:
                _ACTIVE[0] -= 1
            try:
                self.writer.close()
            except Exception:
                pass

    async def _handle_data(self) -> None:
        # A per-recipient DATA-stage behaviour fails the whole message post-DATA.
        fail = next((b for r in self.rcpts if (b := _behavior_for(r, "data"))), None)
        await self._send("354 End data with <CR><LF>.<CR><LF>")
        chunks = []
        while True:
            line = await self._read_line()
            if line == ".":
                break
            chunks.append(line[1:] if line.startswith("..") else line)
        if fail:
            await self._send(f"{fail['code']} {fail.get('message', 'rejected')}")
            self.mail_from = None
            self.rcpts = []
            return
        # Optional dwell so this connection stays open long enough for the
        # concurrency oracle to observe overlap (connection-cap scenario).
        with _LOCK:
            hold_ms = _HOLD_MS[0]
        if hold_ms > 0:
            await asyncio.sleep(hold_ms / 1000.0)
        _record(
            {
                "ts": time.time(),
                "ehlo": self.ehlo,
                "peer_ip": self.peer_ip,
                "mail_from": self.mail_from,
                "rcpts": list(self.rcpts),
                "data": "\n".join(chunks),
            }
        )
        await self._send("250 2.0.0 OK: queued")
        self.mail_from = None
        self.rcpts = []


def _addr(arg: str) -> str:
    """Extract the address from `FROM:<a@b>` / `TO:<a@b>` (or a bare token)."""
    s = arg
    if ":" in s:
        s = s.split(":", 1)[1]
    s = s.strip()
    if s.startswith("<") and ">" in s:
        s = s[1 : s.index(">")]
    return s.strip()


async def _handle(reader, writer):
    await SmtpSession(reader, writer).run()


class _Control(BaseHTTPRequestHandler):
    def log_message(self, *_):  # silence access logging
        pass

    def _json(self, code: int, payload) -> None:
        body = json.dumps(payload).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        if self.path == "/healthz":
            self._json(200, {"status": "ok"})
        elif self.path == "/messages":
            with _LOCK:
                self._json(200, list(_MESSAGES))
        elif self.path == "/webhooks":
            with _LOCK:
                self._json(200, list(_WEBHOOKS))
        elif self.path == "/stats":
            with _LOCK:
                self._json(
                    200,
                    {
                        "active": _ACTIVE[0],
                        "max_concurrent": _MAX_CONCURRENT[0],
                        "total": len(_MESSAGES),
                        "hold_ms": _HOLD_MS[0],
                    },
                )
        else:
            self._json(404, {"error": "not found"})

    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0") or "0")
        raw = self.rfile.read(length) if length else b""
        if self.path == "/webhook":
            # Record every attempt (headers lowercased + body), then decide the status.
            hdrs = {k.lower(): v for k, v in self.headers.items()}
            with _LOCK:
                fail = _WEBHOOK_FAIL_FIRST[0] > 0
                if fail:
                    _WEBHOOK_FAIL_FIRST[0] -= 1
                status = 503 if fail else 200
                _WEBHOOKS.append(
                    {
                        "headers": hdrs,
                        "body": raw.decode("utf-8", "replace"),
                        "status": status,
                    }
                )
            self._json(status, {"status": "received" if status == 200 else "retry"})
            return
        if self.path == "/webhook-behavior":
            try:
                b = json.loads(raw or b"{}")
            except ValueError:
                self._json(400, {"error": "bad json"})
                return
            with _LOCK:
                _WEBHOOK_FAIL_FIRST[0] = int(b.get("fail_first", 0))
            self._json(200, {"status": "programmed"})
            return
        if self.path == "/reset":
            with _LOCK:
                _MESSAGES.clear()
                _BEHAVIORS.clear()
                _WEBHOOKS.clear()
                _WEBHOOK_FAIL_FIRST[0] = 0
                _MAX_CONCURRENT[0] = _ACTIVE[0]
                _HOLD_MS[0] = 0
            self._json(200, {"status": "reset"})
        elif self.path == "/hold":
            try:
                b = json.loads(raw or b"{}")
            except ValueError:
                self._json(400, {"error": "bad json"})
                return
            with _LOCK:
                _HOLD_MS[0] = int(b.get("ms", 0))
            self._json(200, {"status": "programmed", "hold_ms": _HOLD_MS[0]})
        elif self.path == "/behavior":
            try:
                b = json.loads(raw or b"{}")
                rcpt = b["recipient"].lower()
            except (ValueError, KeyError):
                self._json(400, {"error": "need recipient"})
                return
            with _LOCK:
                _BEHAVIORS[rcpt] = {
                    "stage": b.get("stage", "rcpt"),
                    "code": int(b.get("code", 550)),
                    "message": b.get("message", "5.0.0 rejected by sink policy"),
                }
            self._json(200, {"status": "programmed"})
        else:
            self._json(404, {"error": "not found"})


def _start_control(port: int) -> None:
    ThreadingHTTPServer(("0.0.0.0", port), _Control).serve_forever()


async def main() -> None:
    smtp_port = int(os.environ.get("SINK_SMTP_PORT", "25"))
    http_port = int(os.environ.get("SINK_HTTP_PORT", "8025"))
    threading.Thread(target=_start_control, args=(http_port,), daemon=True).start()
    server = await asyncio.start_server(_handle, "0.0.0.0", smtp_port)
    print(f"sink: SMTP :{smtp_port}  control :{http_port}", flush=True)
    async with server:
        await server.serve_forever()


if __name__ == "__main__":
    asyncio.run(main())
