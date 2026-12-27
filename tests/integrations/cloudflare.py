"""A mock of the Cloudflare DNS API. Records go to pebble-challtestsrv, so the
test authority really sees them. It knows the zone example.test."""

import json
import os
import re
import urllib.request
import uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlparse

UPSTREAM = os.environ["CHALLTESTSRV"]
ZONES = {"zone-1": "example.test"}
RECORDS = {}


def upstream(path, body):
    request = urllib.request.Request(UPSTREAM + path, json.dumps(body).encode(), method="POST")
    urllib.request.urlopen(request, timeout=5).close()


class Handler(BaseHTTPRequestHandler):
    def reply(self, status, result=None, error=None):
        body = json.dumps({
            "success": error is None,
            "errors": [] if error is None else [{"code": status, "message": error}],
            "result": result,
        }).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def allowed(self):
        if self.headers.get("Authorization") == "Bearer test-token":
            return True
        self.reply(403, error="Authentication error")
        return False

    def do_GET(self):
        if not self.allowed():
            return
        url = urlparse(self.path)
        query = parse_qs(url.query)
        name = query.get("name", [None])[0]
        if url.path == "/client/v4/zones":
            self.reply(200, [{"id": i, "name": n} for i, n in ZONES.items() if name in (None, n)])
        elif url.path.endswith("/dns_records"):
            self.reply(200, [r for r in RECORDS.values() if name in (None, r["name"])])
        else:
            self.reply(404, error="not found")

    def do_POST(self):
        length = int(self.headers.get("Content-Length", 0))
        body = json.loads(self.rfile.read(length) or b"{}")
        if not self.allowed():
            return
        record = {**body, "id": uuid.uuid4().hex}
        RECORDS[record["id"]] = record
        upstream("/set-txt", {"host": record["name"] + ".", "value": record["content"].strip('"')})
        self.reply(200, record)

    def do_DELETE(self):
        if not self.allowed():
            return
        match = re.fullmatch(r"/client/v4/zones/[^/]+/dns_records/([^/]+)", self.path)
        record = RECORDS.pop(match.group(1), None) if match else None
        if record is None:
            return self.reply(404, error="Record does not exist.")
        upstream("/clear-txt", {"host": record["name"] + "."})
        self.reply(200, {"id": record["id"]})


ThreadingHTTPServer(("", 8080), Handler).serve_forever()
