"""Kleiner Simulator der lesenden API eines RustDesk-Servers Pro für Tests (nur 127.0.0.1).
Aufruf:  python -I mock_rustdesk.py <port>

Nachgebildet sind nur die Abfragen, die der Remote Manager benutzt (docs/RUSTDESK.md §3) – nach der Dokumentation und den
öffentlichen Skripten von RustDesk, nicht nach einem echten Server. Alle Geräte und Namen sind erfunden.

- Zugang: „Authorization: Bearer rapi_nur-ein-test“
- GET /api/devices, /api/ab/personal, /api/ab/shared/profiles, /api/ab/peers?ab=<guid>, jeweils seitenweise. Der Server
  begrenzt die Seitengröße auf 3 – wer sich auf die gewünschte Größe verlässt, verliert Einträge.
- Adressbücher liefern Köder mit: „password“ und „hash“ dürfen nirgends auftauchen.
- Alles außer GET unter /api wird mit 405 abgewiesen und gezählt, außer im Modus sctg die lesenden POST-Abfragen.
- GET /_state: JSON mit allen API-Aufrufen (Methode, Pfad) – ohne Token
- POST /_mode mit einem Wort als Inhalt schaltet um: normal, umbenannt (Gerät umbenannt, eins mit neuer ID, eins weg),
  ohne-buecher (403 für Adressbücher), alt (404 für Adressbücher), ohne-geraete (403 für die Geräteliste),
  sctg (wie der freie sctgdesk-server: Geräteliste unter /api/peers, Adressbücher nur auf POST, Anmeldung im Browser),
  sctg-dienste (dasselbe mit zwei Anmeldediensten), fehler200 (Fehlertext mit HTTP 200, der das Token wiederholt), html (Webseite statt API), umleitung, langsam
"""
import base64
import json
import sys
import threading
import time
import urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

TOKEN = "rapi_nur-ein-test"
PAGE_MAX = 3
BAIT = "Koeder-Kennwort-darf-nie-erscheinen"
lock = threading.Lock()
calls = []
mode = ["normal"]
logins = {}


def device(n, rid, name, user, os_name, group, note="", last="2026-12-20T09:15:30.123456789"):
    d = {"guid": "dev-%02d" % n, "id": rid, "info": {"device_name": name, "username": user, "os": os_name, "ip": "192.0.2.%d" % n}, "status": 1, "last_online": last}
    if group:
        d["device_group_name"] = group
    if note:
        d["note"] = note
    return d


def devices():
    win, lin = "windows / Windows 11 Pro - 24H2", "linux / Debian 13"
    out = [
        device(1, "100200301", "PC-EMPFANG", "eva", win, "Zentrale", "Empfang, Erdgeschoss"),
        device(2, "100200302", "PC-LAGER-1", "jan", win, "Lager"),
        device(3, "100200303", "PC-LAGER-2", "", win, "Lager", "", "2026-11-03T16:40:00"),
        device(4, "100200304", "NB-MESSE", "kim", win, "Außendienst", "Leihgerät"),
        device(5, "100200305", "KIOSK", "kiosk", lin, "Zentrale"),
        device(6, "100200306", "PC-WERKSTATT", "tom", win, "Lager/Werkstatt"),
        device(7, "100200307", "NB-VERTRIEB", "mia", win, "", "", "2011-11-16T11:55:19"),  # nie gemeldet
        # mit dieser ID ließe sich eine Option einschleusen – der Remote Manager muss sie auslassen
        device(8, "1?password=x", "BOESE", "", win, ""),
    ]
    if mode[0] == "umbenannt":
        out[0]["info"]["device_name"] = "PC-EMPFANG-NEU"
        out[0]["note"] = "Empfang, 1. Stock"
        out[1]["id"] = "900800702"  # gleiches Gerät, neue ID
        del out[4]
    return out


def peer(rid, alias, host, tags, note=""):
    return {"guid": "peer-" + rid, "id": rid, "alias": alias, "hostname": host, "username": "", "platform": "Windows", "note": note, "tags": tags, "password": BAIT, "hash": BAIT, "same_server": True}


BOOKS = {
    "ab-eigen": [peer("100200301", "Empfang", "PC-EMPFANG", ["wichtig"]), peer("555666777", "Rechner Eltern", "HEIM-PC", None)],
    "ab-kunden": [peer("8800%02d" % i, "Kunde %02d" % i, "KUNDE-%02d" % i, ["Kunde"], "Wartung monatlich" if i == 1 else "") for i in range(1, 6)],
}
PROFILES = [{"guid": "ab-kunden", "name": "Kunden", "owner": "demo", "note": "", "rule": 1, "info": {"password": BAIT}}]


def free_peers():
    """Geräteliste, wie sie der sctgdesk-server liefert: andere Feldnamen, keine Seiten, Zeit mit Leerzeichen"""
    return [{"guid": d["guid"], "id": d["id"], "status": 1, "strategy_name": "", "last_online": d["last_online"][:19].replace("T", " "),
             "info": {"cpu": "x", "hostname": d["info"]["device_name"], "id": None, "memory": None, "os": d["info"]["os"], "username": d["info"]["username"] or None, "ip": None}}
            for d in devices()]


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        pass

    def send(self, code, body, ctype="application/json", headers=None):
        data = body if isinstance(body, bytes) else json.dumps(body).encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(data)))
        for k, v in (headers or {}).items():
            self.send_header(k, v)
        self.end_headers()
        self.wfile.write(data)

    def page(self, items, query):
        try:
            current = int(query["current"][0])
            size = min(int(query["pageSize"][0]), PAGE_MAX)
        except (KeyError, ValueError):
            return self.send(400, {"error": "current und pageSize fehlen"})
        part = items[(current - 1) * size:current * size]
        # wie beim Original fehlt „data“, wenn es nichts gibt
        self.send(200, {"total": len(items), "data": part} if part else {"total": len(items)})

    def do_GET(self):
        url = urllib.parse.urlparse(self.path)
        if url.path == "/_state":
            with lock:
                return self.send(200, {"calls": list(calls), "mode": mode[0]})
        if not url.path.startswith("/api/"):
            return self.send(404, b"nicht gefunden", "text/plain")
        with lock:
            calls.append([self.command, self.path])
        m = mode[0]
        if m == "html":
            return self.send(200, b"<!doctype html><title>Anmeldung</title>", "text/html")
        if m == "umleitung":
            return self.send(302, b"", "text/plain", {"Location": "https://woanders.example/login"})
        if m == "langsam":
            time.sleep(1.5)
        free = m.startswith("sctg")
        query = urllib.parse.parse_qs(url.query)
        if free and self.command == "GET":
            if url.path == "/api/login-options":
                return self.send(200, ["oidc/keycloak", "oidc/github"] if m == "sctg-dienste" else ["oidc/keycloak"])
            if url.path == "/api/oidc/auth-query":
                # erst beim zweiten Nachfragen angemeldet
                known = logins.get(query["code"][0])
                if not known or known["uuid"] != query["uuid"][0]:
                    return self.send(200, None)
                known["asked"] += 1
                return self.send(200, None if known["asked"] < 2 else {"access_token": TOKEN, "type": "access_token", "user": {"name": "eva", "info": {}}})
        sent = self.headers.get("Authorization", "")
        if sent != "Bearer " + TOKEN:
            return self.send(401, {"error": "Invalid token " + sent[7:]})
        if m == "fehler200":
            return self.send(200, {"error": "Interner Fehler bei " + sent})
        if free:
            if (self.command, url.path) == ("GET", "/api/peers"):
                return self.send(200, {"msg": "success", "total": len(free_peers()), "data": free_peers()})
            if self.command == "POST" and url.path == "/api/ab/personal":
                return self.send(200, {"guid": "ab-eigen"})
            if self.command == "POST" and url.path == "/api/ab/shared/profiles":
                return self.send(200, {"total": len(PROFILES), "data": PROFILES})
            if self.command == "POST" and url.path == "/api/ab/peers":
                book = BOOKS[query["ab"][0]]
                return self.send(200, {"total": len(book), "data": book})
            return self.send(404, {"error": {"code": 404, "reason": "Not Found", "description": "The requested resource could not be found."}})
        if url.path == "/api/devices":
            return self.send(403, {"error": "No permission"}) if m == "ohne-geraete" else self.page(devices(), query)
        if url.path.startswith("/api/ab/"):
            if m == "ohne-buecher":
                return self.send(403, {"error": "No permission"})
            if m == "alt":
                return self.send(404, b"404 page not found", "text/plain")
            if url.path == "/api/ab/personal":
                return self.send(200, {"guid": "ab-eigen"})
            if url.path == "/api/ab/shared/profiles":
                return self.page(PROFILES, query)
            if url.path == "/api/ab/peers" and query.get("ab", [""])[0] in BOOKS:
                return self.page(BOOKS[query["ab"][0]], query)
        self.send(404, b"404 page not found", "text/plain")

    def other(self):
        body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        if self.command == "POST" and self.path == "/_mode":
            mode[0] = body.decode("utf-8")
            return self.send(200, {})
        if self.command == "POST" and mode[0].startswith("sctg"):
            if self.path == "/api/login":
                ask = json.loads(body)
                with lock:
                    calls.append([self.command, self.path])
                if (ask["username"], ask["password"]) != ("eva", "nur-ein-Beispiel") or not ask["id"] or not ask["uuid"]:
                    return self.send(401, {"error": "Wrong username or password"})
                return self.send(200, {"type": "access_token", "user": {"name": "eva", "admin": False}, "access_token": TOKEN})
            if self.path == "/api/oidc/auth":
                ask = json.loads(body)
                with lock:
                    calls.append([self.command, self.path])
                if ask["op"] not in ("keycloak", "github") or not base64.b64decode(ask["uuid"]) or not ask["deviceInfo"]["name"]:
                    return self.send(200, {"url": "", "code": ""})
                code = "code-%d" % len(logins)
                logins[code] = {"uuid": ask["uuid"], "asked": 0}
                return self.send(200, {"url": "https://anmeldung.example/auth?state=" + code, "code": code})
            return self.do_GET()
        with lock:
            calls.append([self.command, self.path])
        self.send(405, {"error": "nur lesen"})

    do_POST = do_PUT = do_PATCH = do_DELETE = other


if __name__ == "__main__":
    ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), Handler).serve_forever()
