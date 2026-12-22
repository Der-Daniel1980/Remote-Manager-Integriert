"""Kleiner Nextcloud-Simulator für Tests (nur 127.0.0.1): WebDAV (GET/PUT/MKCOL/PROPFIND mit ETag, If-Match,
If-None-Match) und Login Flow v2. Aufruf:  python -I mock_nextcloud.py <port> [--auto-grant] [--root <ordner>]

- Zugang WebDAV: Benutzer „test“, App-Passwort „app-pass-123“ (Basic-Auth)
- Login Flow v2: POST /index.php/login/v2 → login-URL + poll-Endpunkt. Ein GET auf die login-URL „meldet an“.
  Mit --auto-grant gilt die Anmeldung nach dem ersten Poll automatisch als erteilt (für automatische Tests).
- Dateien liegen im Speicher; mit --root zusätzlich in diesem Ordner (zum Nachsehen).
- GET /_state liefert eine JSON-Übersicht (Pfad → ETag, Größe) für Tests.
- POST /_sticky mit Inhalt „1“/„0“: ETag bleibt bei PUT auf eine vorhandene Datei gleich (wie Nextcloud 34 bei mehreren
  Schreibvorgängen in derselben Sekunde) – If-Match schützt dann nicht mehr.
- POST /_inject?path=<pfad> mit Dateiinhalt: direkt nach dem nächsten erfolgreichen PUT auf <pfad> wird der Inhalt durch
  diesen ersetzt (ein anderer Rechner schreibt im selben Moment).
"""
import base64
import hashlib
import json
import os
import sys
import threading
import urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

USER, APP_PASSWORD = "test", "app-pass-123"
files = {}          # pfad -> (bytes, etag)
folders = {""}      # vorhandene Ordner (ohne führenden Schrägstrich)
flows = {}          # token -> {"granted": bool, "polls": int}
lock = threading.Lock()
auto_grant = "--auto-grant" in sys.argv
root = None
if "--root" in sys.argv:
    root = sys.argv[sys.argv.index("--root") + 1]
counter = [0]
sticky = [False]
inject = {}         # pfad -> bytes, ersetzt den Inhalt nach dem nächsten PUT


def new_etag(data):
    counter[0] += 1
    return '"%s-%d"' % (hashlib.sha1(data).hexdigest()[:12], counter[0])


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        sys.stderr.write("[mock] %s %s\n" % (self.command, self.path))

    def send(self, code, body=b"", headers=None, ctype="text/plain"):
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        for k, v in (headers or {}).items():
            self.send_header(k, v)
        self.end_headers()
        if body and self.command != "HEAD":
            self.wfile.write(body)

    def body(self):
        n = int(self.headers.get("Content-Length") or 0)
        return self.rfile.read(n) if n else b""

    def base(self):
        return "http://%s" % self.headers.get("Host")

    def authed(self):
        a = self.headers.get("Authorization", "")
        if not a.startswith("Basic "):
            return False
        try:
            u, p = base64.b64decode(a[6:]).decode("utf-8").split(":", 1)
        except Exception:
            return False
        return u == USER and p == APP_PASSWORD

    def dav_path(self):
        prefix = "/remote.php/dav/files/%s/" % USER
        p = urllib.parse.unquote(urllib.parse.urlparse(self.path).path)
        if not p.startswith(prefix):
            return None
        return p[len(prefix):].strip("/")

    # ---------- Login Flow v2 ----------
    def login_flow(self):
        path = urllib.parse.urlparse(self.path).path
        if self.command == "POST" and path == "/index.php/login/v2":
            self.body()
            token = hashlib.sha1(os.urandom(16)).hexdigest()
            with lock:
                flows[token] = {"granted": False, "polls": 0}
            res = {"poll": {"token": token, "endpoint": self.base() + "/login/v2/poll"},
                   "login": self.base() + "/login/v2/flow/" + token}
            self.send(200, json.dumps(res).encode(), ctype="application/json")
            return True
        if self.command == "GET" and path.startswith("/login/v2/flow/"):
            token = path.rsplit("/", 1)[-1]
            with lock:
                if token in flows:
                    flows[token]["granted"] = True
            self.send(200, "<html><body>Remote Manager Integriert wurde angemeldet. Fenster kann geschlossen werden.</body></html>".encode(), ctype="text/html")
            return True
        if self.command == "POST" and path == "/login/v2/poll":
            form = urllib.parse.parse_qs(self.body().decode())
            token = (form.get("token") or [""])[0]
            with lock:
                f = flows.get(token)
                if f is not None:
                    f["polls"] += 1
                    if auto_grant and f["polls"] >= 2:
                        f["granted"] = True
                    if f["granted"]:
                        del flows[token]
                        res = {"server": self.base(), "loginName": USER, "appPassword": APP_PASSWORD}
                        self.send(200, json.dumps(res).encode(), ctype="application/json")
                        return True
            self.send(404, b"[]", ctype="application/json")
            return True
        return False

    def handle_any(self):
        if self.login_flow():
            return
        url = urllib.parse.urlparse(self.path)
        if self.command == "POST" and url.path == "/_sticky":
            sticky[0] = self.body().strip() == b"1"
            self.send(204, b"")
            return
        if self.command == "POST" and url.path == "/_inject":
            target = (urllib.parse.parse_qs(url.query).get("path") or [""])[0].strip("/")
            data = self.body()
            with lock:
                inject[target] = data
            self.send(204, b"")
            return
        if url.path == "/_state":
            with lock:
                st = {k: {"etag": v[1], "size": len(v[0])} for k, v in files.items()}
            self.send(200, json.dumps(st).encode(), ctype="application/json")
            return
        p = self.dav_path()
        if p is None:
            self.body()
            self.send(404, b"not found")
            return
        if not self.authed():
            self.body()
            self.send(401, b"unauthorized", {"WWW-Authenticate": 'Basic realm="Nextcloud"'})
            return
        cmd = self.command
        with lock:
            if cmd in ("GET", "HEAD"):
                if p in files:
                    data, etag = files[p]
                    self.send(200, data, {"ETag": etag}, ctype="application/octet-stream")
                else:
                    self.send(404, b"not found")
            elif cmd == "PUT":
                data = self.body()
                parent = p.rsplit("/", 1)[0] if "/" in p else ""
                if parent not in folders:
                    self.send(409, b"parent missing")
                    return
                im, inm = self.headers.get("If-Match"), self.headers.get("If-None-Match")
                cur = files.get(p)
                if inm == "*" and cur is not None:
                    self.send(412, b"exists")
                    return
                if im is not None and (cur is None or cur[1] != im):
                    self.send(412, b"changed")
                    return
                etag = cur[1] if (sticky[0] and cur is not None) else new_etag(data)
                files[p] = (data, etag)
                if p in inject:
                    files[p] = (inject.pop(p), etag if sticky[0] else new_etag(data))
                if root:
                    target = os.path.join(root, *p.split("/"))
                    os.makedirs(os.path.dirname(target), exist_ok=True)
                    open(target, "wb").write(data)
                self.send(204 if cur else 201, b"", {"ETag": etag})
            elif cmd == "MKCOL":
                self.body()
                if p in folders:
                    self.send(405, b"exists")
                else:
                    parent = p.rsplit("/", 1)[0] if "/" in p else ""
                    if parent not in folders:
                        self.send(409, b"parent missing")
                    else:
                        folders.add(p)
                        self.send(201, b"")
            elif cmd == "PROPFIND":
                self.body()
                if p in files:
                    xml = ('<?xml version="1.0"?><d:multistatus xmlns:d="DAV:"><d:response><d:propstat><d:prop>'
                           '<d:getetag>%s</d:getetag></d:prop></d:propstat></d:response></d:multistatus>') % files[p][1]
                    self.send(207, xml.encode(), ctype="application/xml")
                elif p in folders:
                    self.send(207, b'<?xml version="1.0"?><d:multistatus xmlns:d="DAV:"/>', ctype="application/xml")
                else:
                    self.send(404, b"not found")
            elif cmd == "DELETE":
                files.pop(p, None)
                self.send(204, b"")
            else:
                self.send(405, b"method")

    do_GET = do_PUT = do_POST = do_HEAD = do_DELETE = handle_any

    def do_MKCOL(self):
        self.handle_any()

    def do_PROPFIND(self):
        self.handle_any()


if __name__ == "__main__":
    port = int(sys.argv[1])
    srv = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    print("Nextcloud-Simulator auf http://127.0.0.1:%d (Benutzer %s)" % (port, USER), flush=True)
    srv.serve_forever()
