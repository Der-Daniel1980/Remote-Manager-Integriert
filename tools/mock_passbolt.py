"""Nachbau von go-passbolt-cli (passbolt) für Tests – docs/PASSWORTMANAGER.md §4.4 und §7.

Konfiguration wie das echte Programm nur über die Umgebung: SERVERADDRESS, USERPRIVATEKEY, USERPASSWORD, MFAMODE,
MFATOTPTOKEN. Zustand in der JSON-Datei aus MOCK_PB_STATE, z. B.
  {"server": "https://passbolt.test", "key_marker": "MOCK-KEY-1", "passphrase": "Phrase-1",
   "mfa": "none" | "totp", "code": "123456", "totp_secret": "JBSWY3DPEHPK3PXP",
   "resources": [ {"id": "…", "name": "…", "username": "…", "uri": "…", "password": "…", "folder_parent_id": ""} ],
   "sleep": 0}
Jeder Aufruf wird unter "calls" protokolliert (Argumente, Namen der überwachten Variablen, stdin-Text gekürzt).
Exit-Code 9 bei Geheimnis in den Argumenten oder unerwartetem stdin; sonst wie das Original: Fehler → Exit 1 und
„Error: …“ auf stderr.
"""
import json
import os
import sys
import time

WATCH = ["RM_MASTER_PASSWORD", "RM_BITWARDEN_PASSWORD", "RM_PASSBOLT_PASSPHRASE", "RM_PASSBOLT_TOTP", "BW_PASSWORD",
         "RM_BW_PASSWORD", "BW_SESSION", "USERPASSWORD", "USERPRIVATEKEY", "MFATOTPTOKEN"]
COLUMNS = ["id", "folder_parent_id", "name", "username", "uri"]


def main():
    sys.stdout.reconfigure(encoding="utf-8")
    sys.stderr.reconfigure(encoding="utf-8")
    path = os.environ["MOCK_PB_STATE"]
    with open(path, encoding="utf-8") as f:
        st = json.load(f)
    args = sys.argv[1:]
    stdin_text = ""
    try:
        stdin_text = sys.stdin.read() if sys.stdin is not None else ""
    except OSError:
        stdin_text = ""
    st.setdefault("calls", []).append({"args": args, "env": sorted(k for k in WATCH if k in os.environ),
                                       "mfamode": os.environ.get("MFAMODE"), "stdin": len(stdin_text)})
    with open(path, "w", encoding="utf-8") as f:
        json.dump(st, f, ensure_ascii=False)

    def guard(msg):
        sys.stderr.write("mock: " + msg)
        sys.exit(9)

    def error(msg):
        sys.stderr.write("Error: " + msg + "\n")
        sys.exit(1)

    known = [st.get("passphrase") or "", st.get("key_marker") or "", st.get("code") or "", st.get("totp_secret") or ""]
    known += [r.get("password") or "" for r in st.get("resources", [])]
    for a in args:
        for s in known:
            if s and s in a:
                guard("Geheimnis in den Argumenten")
    mode = os.environ.get("MFAMODE", "interactive-totp")
    if mode != "interactive-totp" and stdin_text:
        guard("stdin nicht leer")
    if st.get("sleep"):
        time.sleep(st["sleep"])

    server = os.environ.get("SERVERADDRESS", "")
    if not server:
        error("serverAddress is not defined")
    key = os.environ.get("USERPRIVATEKEY", "")
    if not key:
        error("userPrivateKey is not defined")
    if server.rstrip("/") != st.get("server", "").rstrip("/"):
        error("logging in: Do Request: dial tcp: lookup " + server + ": no such host")
    if "-----BEGIN PGP PRIVATE KEY BLOCK-----" not in key or st.get("key_marker", "") not in key:
        error("logging in: authentication failed, check your private key and password")
    if os.environ.get("USERPASSWORD", "") != st.get("passphrase"):
        error("logging in: authentication failed, check your private key and password")
    if st.get("mfa") == "totp":
        if mode == "interactive-totp":
            sys.stdout.write("\n")
            line = stdin_text.split("\n")[0] if "\n" in stdin_text else None
            if line is None:
                error("logging in: MFA: reading TOTP: EOF")
            if line != st.get("code"):
                error("logging in: failed MFA Challenge 3 times")
        elif mode == "noninteractive-totp":
            if os.environ.get("MFATOTPTOKEN", "") != st.get("totp_secret"):
                error("logging in: failed MFA Challenge 3 times")
        else:
            error("logging in: Server requires MFA (TOTP)")

    words = [a for a in args if not a.startswith("-")]
    json_out = "-j" in args or "--json" in args
    if words[:2] == ["list", "resource"]:
        cols = [args[i + 1] for i, a in enumerate(args) if a in ("--column", "-c") and i + 1 < len(args)] or COLUMNS
        cols = [c.lower() for c in cols]
        if not json_out:
            guard("-j fehlt")
        rows = [{c: (r.get(c) or "") for c in cols} for r in st.get("resources", [])]
        sys.stdout.write(json.dumps(rows, ensure_ascii=False, indent=2))
        sys.exit(0)
    if words[:2] == ["get", "resource"]:
        if not json_out:
            guard("-j fehlt")
        rid = args[args.index("--id") + 1] if "--id" in args else ""
        for r in st.get("resources", []):
            if r.get("id") == rid:
                outp = {k: r.get(k) or "" for k in ("folder_parent_id", "name", "username", "uri", "password", "description")}
                outp.update({"deleted": False, "expired": False})
                sys.stdout.write(json.dumps(outp, ensure_ascii=False, indent=2))
                sys.exit(0)
        error("getting resource: The resource does not exist.")
    guard("unbekannter Befehl " + " ".join(words))


if __name__ == "__main__":
    main()
