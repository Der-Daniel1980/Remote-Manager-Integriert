# Eingebautes RDP-Fenster

RDP-Sitzungen können statt in mstsc oder FreeRDP in einem Fenster dieses Programms laufen. Grundlage ist
[IronRDP](https://github.com/Devolutions/IronRDP) von Devolutions (Rust, MIT oder Apache-2.0). Bild, Maus und Vollbildleiste teilt es sich mit
dem RustDesk-Fenster (`src/fernbild.rs`).

**Auswahl:** einmal für alle RDP-Verbindungen, auf der Hauptseite links unten („RDP mit …“) oder unter Einstellungen → RDP. Sie steht als `client`
(`system` oder `builtin`) in den RDP-Standards des Tresors und wird mit abgeglichen. Ein `client` an einer einzelnen Verbindung zählt nicht. Werk ist
das Programm des Systems. Fehlt mstsc bzw. FreeRDP auf einem Rechner oder lässt es sich nicht aufrufen, läuft dort automatisch IronRDP; die
Einstellung bleibt dabei unverändert, und die Statuszeile nennt den Grund. Verfügbar unter Windows und Linux x86_64.

## 1. Aufbau

| Ort | Inhalt |
|---|---|
| `rdp/` (`rm-rdp`) | einziges Paket, das IronRDP kennt: verbinden, Zertifikate, Bild, Tastatur, Geräte. Nach außen nur `rm_rdp::Session` |
| `rdp/ironrdp-client/`, `rdp/ironrdp-pdu/` | Kopien der veröffentlichten Pakete mit unseren Änderungen, eingebunden über `[patch.crates-io]` |
| `rdp/patches/` | dieselben Änderungen als Patches |
| `src/rdpsession.rs` | Einstellungen zusammenstellen, Fenster als eigenen Prozess starten (`--rdp-session`, Angaben über die Standardeingabe) |
| `src/rdpwin.rs` | Fenster und Rückfragen |

Die Einstellungen kommen aus denselben `.rdp`-Zeilen, die auch mstsc bekommt (`rdp::build_lines`).

**Änderungen an IronRDP:**

1. `01-kanaldaten-beim-groessenwechsel`: Während der Server die Bildgröße wechselt, darf er weiter Ton, Bild und Zwischenablage schicken und
   seine Nachrichten komprimieren. IronRDP 0.3.0 bricht dabei ab (FreeRDP als Server) oder wartet endlos (xrdp).
2. `02-schluesselbreite-bei-xrdp`: Jedes xrdp schickt einen Lizenzschlüssel mit 511 statt 512 Bit. IronRDP lehnt ihn ab.

## 2. Sicherheit

- Kennwörter gehen nie über die Befehlszeile und nie ins Protokoll. Im Fenster eingegebene werden nicht gespeichert.
- Mit NLA wird eine Verbindung ohne NLA gar nicht erst angeboten. Kann der Server kein NLA, fragt das Fenster. Danach geht kein Kennwort an
  den Server, man meldet sich auf seinem Bildschirm an.
- Lässt sich ein Zertifikat nicht prüfen, zeigt das Fenster den Fingerabdruck. Gemerkte stehen in `rdp-zertifikate.txt` im lokalen Datenordner
  (Windows `%LOCALAPPDATA%\RemoteManagerIntegriert`). Ändert sich ein gemerktes, warnt es.
- Tasten gehen nur an den Server, solange das Fenster vorn ist und zuletzt ins Bild geklickt wurde.

## 3. Grenzen

Nicht möglich: mehrere Monitore gleichzeitig, Remote Credential Guard, WebAuthn, Kameras, Standort, Plug-&-Play-Geräte; unter Linux auch
Smartcards und serielle Anschlüsse. Das Fenster weist darauf hin oder startet mit einer Erklärung nicht. Unter Linux gibt „Laufwerke“ nur
den Ordner `~/Remote-Austausch` frei, nicht den ganzen Benutzerordner.

`Strg+Alt+Pause` schaltet das Vollbild um.

## 4. IronRDP aktualisieren

1. In `rdp/Cargo.toml` die neue Version von `ironrdp-client` und die dazu passenden übrigen `ironrdp-*` eintragen.
2. `rdp/ironrdp-client` und `rdp/ironrdp-pdu` durch die neuen Pakete ersetzen (ohne `Cargo.toml.orig`, `Cargo.lock`), dann im jeweiligen Ordner
   `patch -p1 < ../patches/0….patch`. Ist ein Fehler dort behoben, entfallen Patch, Kopie und die Zeile in `[patch.crates-io]`.
3. `cargo test -p rm-rdp`, danach die Verbindungstests unten.
4. `python3 tools/licenses.py`.

H.264 übersetzt unter Windows Media Foundation, unter Linux openh264 (wird mitgebaut).

## 5. Verbindungstests

Nur gegen eigene Testserver. Aufbau wie in [RDP-LINUX.md](RDP-LINUX.md), dazu einer ohne NLA (`freerdp-shadow-cli3 /port:33894 /sec:tls -auth`).

```bash
RM_RDP_NLA=127.0.0.1:33893 RM_RDP_OHNE=127.0.0.1:33894 RM_RDP_BENUTZER=tester RM_RDP_KENNWORT='<Testkennwort>' \
  cargo test -p rm-rdp --test live -- --nocapture
RM_RDPWIN_TEST=<Angaben.json> RM_RDPWIN_PW='<Testkennwort>' RM_RDPWIN_OUT=<Ordner> RM_RDPWIN_SCRIPT='bis:Login;pw;enter;bis:Certificate;ja;bis:Running;s:bild;q' \
  cargo test --bin remote-manager-integriert rdpwin_live -- --ignored --nocapture
```

Die Schritte des Fenstertests stehen am Test in `src/rdpwin.rs`.

## 6. Rechenaufwand

Gemessen mit `RM_RDP_MESSEN=127.0.0.1:<Port> cargo test --release -p rm-rdp --test live load -- --ignored --nocapture` gegen `freerdp-shadow-cli3`
mit durchlaufendem Text (1280×800, 34 Bilder/s, rund 33 Mio. Bildpunkte/s, RemoteFX): 79 % eines Kerns ohne das Zeichnen im Fenster, `xfreerdp3`
braucht für dieselbe Quelle samt Zeichnen 168 %. Zwei Drittel davon entfallen auf das Entpacken in IronRDP (`rlgr::decode`), das Abholen der
geänderten Flächen auf etwa 1 %. Ein Schnellweg in `rlgr::decode` brachte dort 8 bis 17 %, also höchstens 10 % insgesamt; dafür lohnt kein weiteres geändertes Paket.
