"""Kleiner OneDrive-Simulator für Tests (nur 127.0.0.1): Microsoft-Anmeldung (Authorization Code Flow mit PKCE,
Token-Erneuerung) und Microsoft Graph für eine Datei. Aufruf:  python -I mock_onedrive.py <port>

Anmeldung (docs/SYNC.md §6.3), Anwendungs-ID fest 11111111-2222-3333-4444-555555555555:
- GET  /<mandant>/oauth2/v2.0/authorize?...  → 302 auf redirect_uri mit code und state (der Test spielt den Browser).
  Mit dem zusätzlichen Parameter deny=1 antwortet die Seite mit error=access_denied.
- POST /<mandant>/oauth2/v2.0/token          → prüft Code, redirect_uri und code_verifier (PKCE S256) bzw. das
  Refresh-Token. Jede Erneuerung liefert ein NEUES Refresh-Token; das alte gilt danach nicht mehr.

Graph (alle Aufrufe brauchen ein gültiges Bearer-Token):
- GET  /v1.0/me/drive                                   → Besitzer „Test Benutzer“
- GET  /v1.0/me/drive/root:/<pfad>                      → Eigenschaften mit eTag und @microsoft.graph.downloadUrl (404)
- GET  /v1.0/me/drive/root:/<pfad>:/content             → 302 auf die Download-Adresse
- PUT  /v1.0/me/drive/root:/<pfad>:/content             → If-Match (412), ?@microsoft.graph.conflictBehavior=fail (409),
                                                          Elternordner muss existieren (404)
- POST /v1.0/me/drive/root/children, /v1.0/me/drive/root:/<ordner>:/children → Ordner anlegen (201, 409 = vorhanden)
- GET  /_download/<token>                               → Dateiinhalt; mit Authorization-Kopfzeile: 400 (darf nicht mitkommen)

Steuerung für Tests:
- POST /_sticky „1“/„0“: eTag bleibt beim Überschreiben gleich (If-Match schützt dann nicht mehr)
- POST /_inject?path=<pfad> mit Inhalt: direkt nach dem nächsten PUT auf <pfad> ersetzt dieser Inhalt die Datei
- POST /_nourl „1“/„0“: Eigenschaften ohne @microsoft.graph.downloadUrl (Abruf dann über :/content)
- POST /_revoke: alle Refresh-Token ungültig
- GET  /_state: JSON-Übersicht (Pfad → eTag, Größe; Ordner)
"""
import base64
import hashlib
import json
import os
import sys
import threading
import urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

CLIENT_ID = "11111111-2222-3333-4444-555555555555"
files = {}            # pfad -> (bytes, etag)
folders = {""}        # vorhandene Ordner
codes = {}            # code -> (challenge, redirect_uri)
refresh_tokens = set()
access_tokens = set()
downloads = {}        # token -> pfad
lock = threading.Lock()
counter = [0]
sticky = [False]
nourl = [False]
inject = {}
ROOT = "/v1.0/me/drive/root"


def rnd():
    return hashlib.sha1(os.urandom(16)).hexdigest()


def new_etag():
    counter[0] += 1
    return '"{%s},%d"' % (rnd()[:32].upper(), counter[0])


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        sys.stderr.write("[mock] %s %s\n" % (self.command, self.path))

    def send(self, code, body=b"", headers=None, ctype="application/json"):
        if isinstance(body, (dict, list)):
            body = json.dumps(body).encode()
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        for k, v in (headers or {}).items():
            self.send_header(k, v)
        self.end_headers()
        if body:
            self.wfile.write(body)

    def body(self):
        n = int(self.headers.get("Content-Length") or 0)
        return self.rfile.read(n) if n else b""

    def base(self):
        return "http://%s" % self.headers.get("Host")

    def error(self, code, name):
        self.send(code, {"error": {"code": name, "message": name}})

    # ---------- Anmeldung ----------
    def login(self, url, q):
        if self.command == "GET" and url.path.endswith("/oauth2/v2.0/authorize"):
            g = lambda k: (q.get(k) or [""])[0]
            redirect = g("redirect_uri")
            ok = (g("client_id") == CLIENT_ID and g("response_type") == "code" and g("code_challenge_method") == "S256"
                  and g("code_challenge") and g("state") and redirect.startswith("http://localhost:")
                  and "offline_access" in g("scope").split() and "Files.ReadWrite" in g("scope").split())
            if not ok:
                self.send(400, b"ungueltige Anfrage", ctype="text/plain")
                return True
            if g("deny") == "1":
                to = "%s/?error=access_denied&error_description=%s&state=%s" % (
                    redirect, urllib.parse.quote("AADSTS65004: Der Benutzer hat abgelehnt.\r\nTrace ID: x"), g("state"))
            else:
                code = rnd()
                with lock:
                    codes[code] = (g("code_challenge"), redirect)
                to = "%s/?code=%s&state=%s" % (redirect, code, g("state"))
            self.send(302, b"", {"Location": to})
            return True
        if self.command == "POST" and url.path.endswith("/oauth2/v2.0/token"):
            form = urllib.parse.parse_qs(self.body().decode())
            g = lambda k: (form.get(k) or [""])[0]
            bad = lambda why: self.send(400, {"error": "invalid_grant", "error_description": "AADSTS70008: %s\r\nTrace ID: x" % why})
            if g("client_id") != CLIENT_ID:
                self.send(400, {"error": "unauthorized_client", "error_description": "AADSTS700016: Anwendung unbekannt.\r\nTrace ID: x"})
                return True
            with lock:
                if g("grant_type") == "authorization_code":
                    entry = codes.pop(g("code"), None)
                    challenge = base64.urlsafe_b64encode(hashlib.sha256(g("code_verifier").encode()).digest()).rstrip(b"=").decode()
                    if entry is None or entry[1] != g("redirect_uri") or entry[0] != challenge:
                        bad("Code, redirect_uri oder code_verifier passen nicht.")
                        return True
                elif g("grant_type") == "refresh_token":
                    if g("refresh_token") not in refresh_tokens:
                        bad("Refresh-Token ungueltig.")
                        return True
                    refresh_tokens.discard(g("refresh_token"))
                else:
                    self.send(400, {"error": "unsupported_grant_type", "error_description": "?"})
                    return True
                access, refresh = "at-" + rnd(), "rt-" + rnd()
                access_tokens.add(access)
                refresh_tokens.add(refresh)
            self.send(200, {"token_type": "Bearer", "expires_in": 3600, "scope": "Files.ReadWrite", "access_token": access, "refresh_token": refresh})
            return True
        return False

    def authed(self):
        a = self.headers.get("Authorization", "")
        return a.startswith("Bearer ") and a[7:] in access_tokens

    def item(self, path, etag):
        res = {"id": hashlib.sha1(path.encode()).hexdigest(), "name": path.rsplit("/", 1)[-1], "eTag": etag}
        if not nourl[0]:
            res["@microsoft.graph.downloadUrl"] = self.download_url(path)
        return res

    def download_url(self, path):
        tok = rnd()
        downloads[tok] = path
        return "%s/_download/%s" % (self.base(), tok)

    def handle_any(self):
        url = urllib.parse.urlparse(self.path)
        q = urllib.parse.parse_qs(url.query)
        path = urllib.parse.unquote(url.path)
        if self.login(url, q):
            return
        # ---------- Steuerung ----------
        if self.command == "POST" and path in ("/_sticky", "/_nourl"):
            (sticky if path == "/_sticky" else nourl)[0] = self.body().strip() == b"1"
            self.send(204)
            return
        if self.command == "POST" and path == "/_revoke":
            self.body()
            with lock:
                refresh_tokens.clear()
            self.send(204)
            return
        if self.command == "POST" and path == "/_inject":
            data = self.body()
            with lock:
                inject[(q.get("path") or [""])[0].strip("/")] = data
            self.send(204)
            return
        if path == "/_state":
            with lock:
                st = {"files": {k: {"etag": v[1], "size": len(v[0])} for k, v in files.items()}, "folders": sorted(folders)}
            self.send(200, st)
            return
        if self.command == "GET" and path.startswith("/_download/"):
            if self.headers.get("Authorization"):
                self.send(400, b"Authorization darf hier nicht mitkommen", ctype="text/plain")
                return
            with lock:
                p = downloads.pop(path.rsplit("/", 1)[-1], None)
                entry = files.get(p) if p is not None else None
            if entry is None:
                self.send(404, b"", ctype="text/plain")
            else:
                self.send(200, entry[0], ctype="application/octet-stream")
            return
        # ---------- Graph ----------
        if not path.startswith("/v1.0/"):
            self.body()
            self.send(404, b"not found", ctype="text/plain")
            return
        data = self.body()
        if not self.authed():
            self.error(401, "InvalidAuthenticationToken")
            return
        if self.command == "GET" and path == "/v1.0/me/drive":
            self.send(200, {"id": "d1", "driveType": "business", "owner": {"user": {"displayName": "Test Benutzer"}}})
            return
        if self.command == "POST" and (path == ROOT + "/children" or (path.startswith(ROOT + ":/") and path.endswith(":/children"))):
            parent = "" if path == ROOT + "/children" else path[len(ROOT) + 2:-len(":/children")].strip("/")
            name = json.loads(data.decode()).get("name", "")
            with lock:
                if parent not in folders or not name:
                    self.error(404, "itemNotFound")
                    return
                full = (parent + "/" + name).strip("/")
                if full in folders:
                    self.error(409, "nameAlreadyExists")
                    return
                folders.add(full)
            self.send(201, {"id": rnd(), "name": name, "folder": {}})
            return
        if not path.startswith(ROOT + ":/"):
            self.error(404, "itemNotFound")
            return
        rest = path[len(ROOT) + 2:]
        content = rest.endswith(":/content")
        p = (rest[:-len(":/content")] if content else rest).strip("/")
        with lock:
            if self.command == "GET":
                if p not in files:
                    self.error(404, "itemNotFound")
                elif content:
                    self.send(302, b"", {"Location": self.download_url(p)})
                else:
                    self.send(200, self.item(p, files[p][1]))
                return
            if self.command == "PUT" and content:
                parent = p.rsplit("/", 1)[0] if "/" in p else ""
                if parent not in folders:
                    self.error(404, "itemNotFound")
                    return
                existing = files.get(p)
                if existing is not None and (q.get("@microsoft.graph.conflictBehavior") or [""])[0] == "fail":
                    self.error(409, "nameAlreadyExists")
                    return
                im = self.headers.get("If-Match")
                if im is not None and (existing is None or existing[1] != im):
                    self.error(412, "resourceModified")
                    return
                etag = existing[1] if (existing is not None and sticky[0]) else new_etag()
                files[p] = (data, etag)
                if p in inject:
                    files[p] = (inject.pop(p), etag if sticky[0] else new_etag())
                self.send(201 if existing is None else 200, {"id": hashlib.sha1(p.encode()).hexdigest(), "name": p.rsplit("/", 1)[-1], "eTag": etag, "size": len(data)})
                return
        self.error(405, "methodNotAllowed")

    do_GET = do_PUT = do_POST = handle_any


if __name__ == "__main__":
    port = int(sys.argv[1]) if len(sys.argv) > 1 and sys.argv[1].isdigit() else 18555
    srv = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    sys.stderr.write("[mock] OneDrive-Simulator auf http://127.0.0.1:%d\n" % port)
    try:
        srv.serve_forever()
    except KeyboardInterrupt:
        pass
