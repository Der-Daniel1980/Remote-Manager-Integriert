"""Nachbau der Bitwarden CLI (bw) für Tests – docs/PASSWORTMANAGER.md §4.3 und §7.

Zustand in der JSON-Datei aus MOCK_BW_STATE, z. B.
  {"server": null, "email": "privat@example.org", "logged_in": true, "password": "Master-1",
   "session": null, "items": [ { "id": "…", "type": 1, "name": "…", "login": {…} } ], "sleep": 0}
Jeder Aufruf wird unter "calls" protokolliert (Argumente + Namen der überwachten Umgebungsvariablen).
Schlägt mit Exit-Code 9 fehl, wenn ein Geheimnis in den Argumenten steht, --nointeraction/--response fehlen,
BW_NOINTERACTION nicht "true" ist oder auf stdin etwas ankommt.
"""
import json
import os
import secrets
import sys
import time

WATCH = ["RM_MASTER_PASSWORD", "RM_BITWARDEN_PASSWORD", "RM_PASSBOLT_PASSPHRASE", "RM_PASSBOLT_TOTP", "BW_PASSWORD",
         "RM_BW_PASSWORD", "BW_SESSION", "USERPASSWORD", "USERPRIVATEKEY", "MFATOTPTOKEN"]
WITH_VALUE = {"--passwordenv", "--session", "--search", "--folderid", "--organizationid", "--collectionid", "--url"}


def main():
    sys.stdout.reconfigure(encoding="utf-8")
    path = os.environ["MOCK_BW_STATE"]
    with open(path, encoding="utf-8") as f:
        st = json.load(f)

    def save():
        with open(path, "w", encoding="utf-8") as f:
            json.dump(st, f, ensure_ascii=False)

    args = sys.argv[1:]
    st.setdefault("calls", []).append({"args": args, "env": sorted(k for k in WATCH if k in os.environ)})
    save()

    def guard(msg):
        sys.stderr.write("mock: " + msg)
        sys.exit(9)

    known = [st.get("password") or "", st.get("session") or ""]
    for it in st.get("items", []):
        known.append((it.get("login") or {}).get("password") or "")
        known.append((it.get("sshKey") or {}).get("privateKey") or "")
    for a in args:
        for s in known:
            if s and s in a:
                guard("Geheimnis in den Argumenten")
    if "--nointeraction" not in args or "--response" not in args:
        guard("--nointeraction/--response fehlen")
    if os.environ.get("BW_NOINTERACTION") != "true":
        guard("BW_NOINTERACTION fehlt")
    if sys.stdin is not None and not sys.stdin.closed:
        try:
            if sys.stdin.read():
                guard("stdin nicht leer")
        except OSError:
            pass
    if st.get("sleep"):
        time.sleep(st["sleep"])
        # Nachweis für Tests: der Prozess hat die Pause überlebt (bei einer Zeitüberschreitung darf das nicht passieren)
        with open(path, encoding="utf-8") as f:
            st = json.load(f)
        st["woke"] = st.get("woke", 0) + 1
        save()

    words, opts, i = [], {}, 0
    while i < len(args):
        a = args[i]
        if a in WITH_VALUE:
            opts[a] = args[i + 1] if i + 1 < len(args) else ""
            i += 2
            continue
        if not a.startswith("--"):
            words.append(a)
        i += 1

    def out(data):
        sys.stdout.write(json.dumps({"success": True, "data": data}, ensure_ascii=False))
        sys.stdout.flush()
        sys.exit(0)

    def fail(message):
        sys.stdout.write(json.dumps({"success": False, "message": message}, ensure_ascii=False))
        sys.stdout.flush()
        sys.exit(1)

    def message(title):
        out({"noColor": False, "object": "message", "title": title, "message": None})

    def unlocked():
        s = os.environ.get("BW_SESSION")
        return bool(s) and s == st.get("session")

    def need_session():
        if not st.get("logged_in"):
            fail("You are not logged in.")
        if not unlocked():
            fail("Vault is locked.")

    cmd = " ".join(words[:2])
    if words[:1] == ["status"]:
        # wie das Original: TemplateResponse → {"object":"template","template":{…}}
        out({"object": "template", "template": {
            "serverUrl": st.get("server"),
            "lastSync": "2026-11-18T08:00:00.000Z" if st.get("logged_in") else None,
            "userEmail": st.get("email") if st.get("logged_in") else None,
            "userId": "0d0c0b0a-0000-4000-8000-000000000001" if st.get("logged_in") else None,
            "status": "unauthenticated" if not st.get("logged_in") else ("unlocked" if unlocked() else "locked"),
        }})
    if cmd == "config server":
        if st.get("logged_in"):
            fail("Logout required before server config update.")
        url = words[2] if len(words) > 2 else None
        st["server"] = None if url in (None, "bitwarden.com", "https://bitwarden.com") else url
        save()
        message("Saved setting `config`.")
    if words[:1] == ["unlock"]:
        if not st.get("logged_in"):
            fail("You are not logged in.")
        var = opts.get("--passwordenv", "")
        pw = os.environ.get(var, "") if var else ""
        if not pw:
            fail("Master password is required. Try again in interactive mode or provide a password file or environment variable.")
        if pw != st.get("password"):
            fail("Invalid master password.")
        st["session"] = secrets.token_urlsafe(48)
        save()
        out({"noColor": False, "object": "message", "title": "Your vault is now unlocked!", "message": "…", "raw": st["session"]})
    if words[:1] == ["sync"]:
        if not st.get("logged_in"):
            fail("You are not logged in.")
        if st.get("sync_fails"):
            fail("Syncing failed: Failed to fetch")
        message("Syncing complete.")
    if words[:1] == ["lock"]:
        st["session"] = None
        save()
        message("Your vault is locked.")
    if cmd == "list items":
        need_session()
        items = [it for it in st.get("items", []) if not it.get("deletedDate")]
        out({"object": "list", "data": items})
    if cmd == "get item":
        need_session()
        target = words[2] if len(words) > 2 else ""
        for it in st.get("items", []):
            if it.get("id") == target and not it.get("deletedDate"):
                out(dict(it, object="item"))
        fail("Not found.")
    if words[:1] == ["login"]:
        fail("mock: login nur interaktiv")
    fail("mock: unbekannter Befehl " + " ".join(words))


if __name__ == "__main__":
    main()
