# RDP unter Linux

## Ablauf

Ohne FreeRDP oder mit der Auswahl „RDP mit IronRDP“ läuft RDP im eigenen Fenster, siehe [RDP.md](RDP.md). Sonst gilt:

`src/launch.rs` startet das erste gefundene FreeRDP (`xfreerdp3`, `xfreerdp`, `sdl-freerdp3` …) mit den Parametern aus `src/rdp.rs`. Das Kennwort geht
über die Standardeingabe (`/from-stdin:force`) und nur mit NLA (`/sec:nla`), nie über die Befehlszeile und nie an einen Server ohne NLA.

`src/freerdp.rs` wertet Endcode und Fehlerausgabe aus. Daraus wird nichts (Fenster geschlossen, abgemeldet), eine Meldung oder eine Rückfrage
(`src/rdpui.rs`): Anmeldung, geändertes Zertifikat, Server ohne NLA. Mit der Antwort startet dieselbe Verbindung noch einmal.

- **Zertifikat annehmen** entfernt nur den Eintrag dieses Rechners, bei FreeRDP 3 `~/.config/freerdp/server/<Rechner>_<Port>.pem`, bei
  FreeRDP 2 die Zeile in `~/.config/freerdp/known_hosts2`. Außerhalb von `~/.config/freerdp` wird nie etwas geändert.
- **Mikrofon:** Ohne Tonsystem bricht FreeRDP die Sitzung ab und versucht es mit „Automatisch wiederverbinden“ endlos. Der Launcher beendet es dann und
  meldet den Grund.
- **Restricted Admin** braucht unter Linux trotzdem Benutzer und Kennwort. FreeRDP meldet sich damit an, gibt sie aber nicht an den Server weiter.
  **Remote Credential Guard** nimmt das Kerberos-Ticket des angemeldeten Benutzers (`kinit`).

## Geprüft

Mit FreeRDP 2.11 und 3 unter Ubuntu 24.04 gegen eigene Testserver (`freerdp-shadow-cli3` mit NLA, `xrdp` ohne NLA): Kennwort gespeichert, abgefragt,
falsch, mit Domäne; Fenster und Vollbild; geändertes Zertifikat; Server aus; falscher Name; alle Anzeige- und Umleitungsoptionen werden angenommen.

Nicht geprüft: Windows als Gegenstelle, RD-Gateway, Remote Credential Guard, Smartcard und Drucker mit echten Geräten.

## Testaufbau

```bash
sudo apt install freerdp3-x11 freerdp3-shadow-x11 winpr3-utils xvfb openbox xterm
Xvfb :8 & Xvfb :9 &
winpr-hash3 -u tester -p '<Testkennwort>' -f sam > /tmp/sam
DISPLAY=:8 xterm & DISPLAY=:8 freerdp-shadow-cli3 /bind-address:127.0.0.1 /port:33893 /sam-file:/tmp/sam /sec:nla &
DISPLAY=:9 RM_RDP_TEST=127.0.0.1:33893 RM_RDP_USER=tester RM_RDP_PW='<Testkennwort>' \
  cargo test --test rdp_live rdp_linux_live -- --ignored --nocapture
```

Weitere Umgebungsvariablen (Optionen, Antworten auf Rückfragen) stehen am Test in `tests/rdp_live.rs`. `linux_test_vault` legt dort einen Tresor an, mit
dem sich dasselbe im ganzen Fenster prüfen lässt.
