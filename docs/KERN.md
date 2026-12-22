# Eingebaute RustDesk-Sitzung

„Verbinden“ bei einem RustDesk-Gerät öffnet ein eigenes Sitzungsfenster (Windows, Linux x86_64). Die Verbindung selbst macht der Quellcode von
[RustDesk](https://github.com/rustdesk/rustdesk), die Oberfläche ist unsere, geschrieben mit egui. Umgekehrt lässt sich dieser PC
freigeben (§3), ohne dass RustDesk installiert ist. Nicht dabei sind Flutter, Sciter, der Windows-Dienst, Installation und Aktualisierung von RustDesk.

Version und Commit der übernommenen Quellen stehen an genau einer Stelle: [`kern/STAND`](../kern/STAND).

## 1. Aufbau

| Ort | Inhalt |
|---|---|
| `kern/rustdesk/` | unveränderte Dateien aus RustDesk, ausgewählt in `kern/dateien.txt`. **Nie von Hand ändern** – das Skript überschreibt sie |
| `kern/patches/` | Änderungen daran, möglichst wenige: 01 ohne Kamera, 02 annehmende Seite ohne Terminal, Drucker, Kamera u. Ä., 03 nur freigegebene Rechte |
| `kern/ersatz/` | kleine eigene Dateien anstelle der weggelassenen Teile (Dienst, IPC, Oberfläche, Windows-Installation …) |
| `kern/ersatz/viewer.rs` | Schnittstelle nach außen fürs Steuern: verbinden, Zustand, Bild, Maus, Tastatur |
| `kern/ersatz/host.rs` | Schnittstelle nach außen fürs Freigeben: ID, Einmalkennwort, Anfragen, feste Einstellungen |
| `kern/wurzel.rs` | Liste der Module, wird zu `kern/rustdesk/src/lib.rs` |
| `kern/scrap/`, `kern/clipboard/` | eigene Hüllen um zwei RustDesk-Bibliotheken, ohne Kamera, ohne Wayland-Aufnahme und ohne Datei-Zwischenablage |
| `kern/native/bauen.sh` | C-Bibliotheken: aom, libvpx, libyuv, opus |
| `src/session.rs` | Serverangaben prüfen, Sitzungsfenster starten |
| `src/sessionui.rs` | Sitzungsfenster |
| `src/host.rs` | Freigabe: Schalter, Prozess starten und beenden, Nachrichten |
| `src/hostrun.rs`, `src/hostwin.rs`, `src/share.rs` | Freigabe-Prozess, Annahmefenster, Eintrag in der Seitenleiste |

Das Programm benutzt nur `rm_kern::viewer` und `rm_kern::host`. Ändert RustDesk seine inneren Schnittstellen, wird höchstens dort und in `kern/ersatz`
angepasst.

**Eigener Prozess je Sitzung:** `remote-manager-integriert.exe --session`. Die Angaben kommen über die Standardeingabe, nicht über die
Befehlszeile. Der Prozess kennt den Tresor nicht: Fehler beim Entschlüsseln fremder Bilddaten erreichen ihn nicht. Sitzungen bleiben
offen, wenn das Hauptfenster geschlossen oder der Tresor gesperrt wird.

## 2. Getrennt vom installierten RustDesk

- `viewer::prepare("RemoteManagerIntegriert")` läuft als Erstes und legt den Programmnamen des Kerns fest. Davon hängt sein Datenordner ab:
  `%APPDATA%\RemoteManagerIntegriert\config` statt `%APPDATA%\RustDesk`. Der Name „RustDesk“ wird abgelehnt.
- Der Kern enthält keinen Code, der Dienst oder Prozesse von RustDesk anspricht (`kern/ersatz/ipc.rs`, `platform.rs`).
- ID-Server, Relay und Schlüssel stehen im Tresor und werden nur im Speicher übergeben.
- **Öffentliche RustDesk-Server werden nie benutzt.** An ihrer Stelle steht im Kern eine Adresse, die es nicht gibt.
- Kennwörter werden abgefragt und nicht gespeichert. Je Gerät merkt sich der Kern in seinem Datenordner nur Anzeigeeinstellungen
  (`peers\<ID>.toml`).
- **Tastatur:** Der Kern hängt sich dafür systemweit ein, sonst kämen Windows-Taste und Alt+Tab nicht an. Das ist nur an, solange unser
  Fenster vorn ist, der Zeiger über dem Bild steht und kein Dialog offen ist. Ein Wächter gibt die Tastatur frei, sobald ein anderes Fenster
  nach vorn kommt.
- **Linux:** Datenordner `~/.config/remotemanagerintegriert`. Das Sitzungsfenster läuft immer über X11, unter Wayland über XWayland: Nur dort kann der
  Kern Tasten wie Alt+Tab übernehmen und erkennen, welches Fenster vorn ist. Fehlt XWayland, sagt eine Meldung das.

## 3. Diesen PC freigeben

```
Hauptfenster ──stdin: Server, „neues Kennwort“, „trennen“──▶  --host  ──stdin: wer, angenommen?──▶  --host-window (je Verbindung)
             ◀─stdout: ID, Kennwort, erreichbar?, wer──────          ◀─stdout: annehmen / ablehnen / trennen──
```

- **Anfangs aus.** Der Schalter steht in `freigabe-an` im lokalen Ordner, nicht im Tresor: Der wird zwischen PCs abgeglichen, und dann gäbe jeder davon sich frei.
- **Drei Prozesse,** damit nichts von außen in den Prozess mit dem entsperrten Tresor kommt. Endet das Hauptfenster, endet auch die Freigabe. Beim Sperren
  des Tresors läuft sie weiter. Startet das Programm gesperrt, beginnt sie nach dem Entsperren, denn die Serverangaben stehen im Tresor.
- **Eigene ID:** Kern-Name `RemoteManagerIntegriertFreigabe`, also ein eigener Datenordner mit eigener ID und eigenen Schlüsseln. RustDesk leitet die ID aus der
  Netzwerkkarte ab; damit sich ein installiertes RustDesk und die Freigabe nicht um dieselbe streiten, vergibt `host::own_id` vor der ersten Anmeldung eine
  zufällige.
- **Herein kommt man** mit dem Einmalkennwort (8 Zeichen, nach jeder Verbindung ein neues) oder wenn jemand am PC „Annehmen“ drückt. Ein festes Kennwort gibt es
  nicht. Unbeantwortete Fragen gelten nach 2 Minuten als abgelehnt, mehr als vier Fenster gibt es nicht gleichzeitig. Ohne Fenster keine Verbindung: Geht es zu, wird getrennt.
- **Freigegeben sind nur** Bild, Maus, Tastatur und Text in der Zwischenablage. Dateien, Terminal, Tunnel, Kamera, Ton, Neustart, Eingabesperre und Privatmodus sind
  fest abgeschaltet (`OPTIONS`); Patch 03 sorgt dafür, dass auch der Server sie nicht freischalten kann.
- **Keine fremden Server:** WebRTC, IPv6- und UDP-Durchstich sind aus, denn dafür fragt RustDesk öffentliche STUN-Server. Meldungen an einen API-Server gibt es nicht.
- **Grenzen:** kein Dienst, also nur bei angemeldetem Benutzer; Anmeldebildschirm und UAC-Abfragen sind weder zu sehen noch zu bedienen, Fenster von Programmen
  mit Administratorrechten nicht zu bedienen. Im selben Netz fragt eventuell die Windows-Firewall; ohne Erlaubnis geht es über den Relay-Server.
  Unter Linux nur mit X11; Eingaben brauchen `libxdo` (Ubuntu: `libxdo3`), das Programm lädt es bei Bedarf.
- Nach einem Neustart des Servers dauert es wie bei RustDesk selbst bis zu einer halben Minute, bis der PC wieder erreichbar ist.

**Nach einem Update prüfen:** ob RustDesk neue Rechte oder Verbindungsarten kennt (`keys::OPTION_ENABLE_*`, `Connection::permission`) und ob neue Wege zu fremden
Servern dazugekommen sind (`rendezvous_mediator.rs`).

## 4. Bauen

Gebaut wird unter Linux oder in WSL; Visual Studio und vcpkg sind nicht nötig.

Werkzeuge: `git`, `perl`, `python3`, `patch`, `cmake`, `ninja`, `make`, `nasm`, `pkg-config`, `libclang` (Ubuntu:
`sudo apt install git perl python3 patch cmake ninja-build make nasm pkg-config libclang-dev`), dazu `zig`, Rust mit
`rustup target add x86_64-pc-windows-gnu` und `cargo install --locked cargo-zigbuild`.

```bash
./build-windows-wsl.sh      # baut beim ersten Mal auch die C-Bibliotheken; Ergebnis in dist/windows
```

`RM_KERN_BAU` nennt den Ordner für die C-Bibliotheken (Vorgabe `~/.cache/rm-kern`), `CARGO_BUILD_JOBS` begrenzt die gleichzeitigen
Aufgaben (Vorgabe 8; mit weniger als 16 GB Arbeitsspeicher kleiner wählen). Liegt `libclang` an einem unüblichen Ort, `LIBCLANG_PATH` setzen.

**Für Linux** (x86_64): `./build-linux.sh`, mit dem Compiler des Systems, ohne zig. Fehlende Pakete nennt das Skript mit dem passenden Befehl.
Es baut die C-Bibliotheken mit `kern/native/bauen.sh linux` in denselben Ordner. Auf anderen Prozessoren entsteht das Programm ohne Kern
(`cfg(sitzungskern)` aus `build.rs`); „Verbinden“ öffnet dort den installierten RustDesk-Client.

Nur für Linux gibt es `kern/ersatz/linux.rs` (Ersatz für PulseAudio und Bildschirmaufnahme) und `kern/xdo` (lädt `libxdo` erst, wenn
jemand diesen PC steuert, damit niemand sie sonst installieren muss). Zum Bauen kommen `libxcb-shm0-dev` und `libxcb-randr0-dev` dazu.

## 5. Neue RustDesk-Version einbinden

1. In [`kern/STAND`](../kern/STAND) `version` (Tag) und `commit` ändern. Den Commit nennt
   `git ls-remote https://github.com/rustdesk/rustdesk <Tag>`.
2. `kern/uebernehmen.sh` ausführen. Das Skript holt genau diesen Stand, kopiert die Dateien aus `kern/dateien.txt` und spielt die Patches
   ein. Es bricht ab, wenn der Commit nicht stimmt, eine Datei fehlt oder ein Patch nicht mehr passt, und nennt die Stelle.
3. `python3 kern/lock-abgleich.py` nimmt die Bibliotheksversionen aus RustDesks `Cargo.lock` auf. Meldet Cargo danach einen Konflikt (zuletzt bei `chrono`), die
   vorige `Cargo.lock` behalten und mit `cargo metadata` nur das Fehlende ergänzen lassen.
4. Vergleichen, was sich bei RustDesk geändert hat:
   - `Cargo.toml` (Abhängigkeiten, Abschnitt `[patch.crates-io]`) → `kern/Cargo.toml` und `Cargo.toml`,
   - `res/vcpkg/*` (Versionen der C-Bibliotheken) → `kern/native/bauen.sh`.
5. `./build-windows-wsl.sh`. Fehlermeldungen zeigen fast immer auf `kern/ersatz`: Dort fehlt dann eine Funktion, die der neue Kern
   zusätzlich aufruft, oder `viewer.rs` muss eine geänderte Funktion der Oberfläche nachziehen.
6. Prüfen: `cargo test`, die Tests des Kerns und den Testaufbau (§6), zuletzt eine Sitzung mit einem eigenen Gerät.
7. `python3 tools/licenses.py`, Version des Remote Managers erhöhen, Setup bauen.

Welche Dateien bei einem Update wirklich anders sind, zeigt danach `git diff --stat kern/rustdesk`.

**Vor jedem Update prüfen:** Der Datenordner des Kerns muss getrennt bleiben. Das stellt der Test `eigener_name_und_ordner` in `viewer.rs`
sicher; schlägt er fehl, den Kern nicht starten.

## 6. Testaufbau

Ein eigener Server (`hbbs`, `hbbr`) und eine eigene Gegenstelle mit virtuellem Bildschirm in WSL, mit Testschlüsseln und ohne die
öffentlichen RustDesk-Server: siehe [`kern/test/LIESMICH.md`](../kern/test/LIESMICH.md).

- `kern/tests/kern.rs`: Name und Datenordner des Kerns, Meldungen, Bildformat, Zwischenablage nur ohne Dateien. Bauen mit den Einstellungen aus `build-windows-wsl.sh`, dann unter
  Windows starten: `cargo-zigbuild test --no-run --target x86_64-pc-windows-gnu -p rm-kern --features rm-kern/selbsttest --test kern`.
- `kern/examples/probe.rs`: verbindet ohne Oberfläche und schreibt ein Bild; die Angaben kommen aus Umgebungsvariablen.
- Test `session_live` in `src/sessionui.rs`: das echte Sitzungsfenster mit eingespielten Mausereignissen, auf Wunsch echten
  Tastendrücken und Bildschirmfotos.
- Alle anderen Tests laufen unter Linux (`cargo test`). In WSL gebaute Testprogramme, die Dateien aus dem Projektordner lesen, schlagen unter
  Windows fehl, weil sie dort den WSL-Pfad suchen.

## 7. Bekannte Grenzen und was noch fehlt

In den ersten rund drei Sekunden nach dem Start eines Sitzungsfensters können unter Windows einzelne Tasten am Tastaturhaken vorbeigehen und beim
Fenster statt beim Gerät ankommen (gemessen, Ursache unbekannt). In der Praxis ist man dann noch beim Kennwort.

Der Kern schickt Tastenlagen, nicht Zeichen: Gerät und eigener PC brauchen dieselbe Tastaturbelegung.

Zwischenablage: Text, formatierter Text und Bilder gehen über den Code von RustDesk (`clipboard.rs`), geschaltet mit dessen Option `disable-clipboard`
je Gerät. Dateien nicht: `kern/clipboard` ist nur die Schnittstelle ohne Funktion. Vor einem neuen Verbindungsaufbau meldet `Viewer::reconnect` den
alten Lauscher ab, sonst ginge Kopiertes an die alte Verbindung – nach einem Update prüfen, ob der Name dort noch stimmt
(`CLIENT_CLIPBOARD_NAME` in `client.rs`).

Es fehlen: mehrere Bildschirme gleichzeitig (gezeigt wird einer, umschalten geht), Dateiübertragung, Ton und Terminal.
Dateien und Terminal öffnen bis dahin den installierten RustDesk-Client. IP-Adressen und `ID@Server` als Ziel gehen nur mit dem
installierten Client.

## 8. Lizenz

RustDesk steht unter der [AGPL-3.0](../LICENSE), Copyright Purslane Ltd. und Mitwirkende. Deshalb steht auch dieses Programm als Ganzes unter
AGPL-3.0. Wer es weitergibt, muss den vollständigen Quellcode dieser Fassung mitgeben oder anbieten. „RustDesk“ ist eine Marke ihrer Inhaber und wird
hier nur genannt, um die Verbindungsart zu beschreiben; Logo und Symbole sind nicht enthalten.
