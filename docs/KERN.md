# Eingebaute RustDesk-Sitzung

„Verbinden“, „Dateien“ und „Terminal“ bei einem RustDesk-Gerät öffnen eigene Fenster (Windows, Linux x86_64). Die Verbindung selbst macht der Quellcode von
[RustDesk](https://github.com/rustdesk/rustdesk), die Oberfläche ist unsere, geschrieben mit egui. Umgekehrt lässt sich dieser PC
freigeben (§3), ohne dass RustDesk installiert ist. Nicht dabei sind Flutter, Sciter, der Windows-Dienst, Installation und Aktualisierung von RustDesk.

Version und Commit der übernommenen Quellen stehen an genau einer Stelle: [`kern/STAND`](../kern/STAND).

## 1. Aufbau

| Ort | Inhalt |
|---|---|
| `kern/rustdesk/` | unveränderte Dateien aus RustDesk, ausgewählt in `kern/dateien.txt`. **Nie von Hand ändern** – das Skript überschreibt sie |
| `kern/patches/` | Änderungen daran, möglichst wenige: 01 ohne Kamera, 02 annehmende Seite ohne Terminal, Drucker, Kamera u. Ä., 03 nur freigegebene Rechte, 04 steuernde Seite (Dateien, Terminal, Geräteschlüssel, Grenzen), 05 Freigabe nur mit dem Nötigen, 06 Sitzungen ohne Zwischenablage |
| `kern/ersatz/` | kleine eigene Dateien anstelle der weggelassenen Teile (Dienst, IPC, Oberfläche, Windows-Installation …) |
| `kern/ersatz/viewer.rs` | Schnittstelle nach außen fürs Steuern: verbinden, Zustand, Bild, Maus, Tastatur; dazu `viewer_dateien.rs` und `viewer_terminal.rs` |
| `kern/ersatz/host.rs` | Schnittstelle nach außen fürs Freigeben: ID, Einmalkennwort, Anfragen, feste Einstellungen |
| `kern/wurzel.rs` | Liste der Module, wird zu `kern/rustdesk/src/lib.rs` |
| `kern/scrap/`, `kern/clipboard/` | eigene Hüllen um zwei RustDesk-Bibliotheken, ohne Kamera, ohne Wayland-Aufnahme und ohne Datei-Zwischenablage |
| `kern/native/bauen.sh` | C-Bibliotheken: aom, libvpx, libyuv, opus |
| `kern/ersatz/viewer_hintergrund.rs` | Steuern ohne Fenster und ohne Zwischenablage, für den [Claude-Zugriff](CLAUDE-ZUGRIFF.md) |
| `src/session.rs` | Serverangaben prüfen, Sitzungsfenster starten |
| `src/sessionui.rs` | Sitzungsfenster |
| `src/dateien.rs`, `src/terminal.rs` | Dateifenster und Terminalfenster |
| `src/anmeldung.rs` | Verbindung und Rückfragen, für alle drei Fenster gleich: Kennwort, Code, Geräteschlüssel, unverschlüsselt, Fehler |
| `src/host.rs` | Freigabe: Schalter, Prozess starten und beenden, Nachrichten |
| `src/hostrun.rs`, `src/hostwin.rs`, `src/share.rs` | Freigabe-Prozess, Annahmefenster, Eintrag in der Seitenleiste |

Das Programm benutzt nur `rm_kern::viewer` und `rm_kern::host`. Ändert RustDesk seine inneren Schnittstellen, wird höchstens dort und in `kern/ersatz`
angepasst.

**Eigener Prozess je Fenster:** `remote-manager-integriert.exe --session`, auch für Dateien und Terminal (`kind` in den Angaben). Die Angaben kommen über die Standardeingabe, nicht über die
Befehlszeile. Der Prozess kennt den Tresor nicht: Fehler beim Entschlüsseln fremder Bilddaten erreichen ihn nicht. Sitzungen bleiben
offen, wenn das Hauptfenster geschlossen oder der Tresor gesperrt wird.

## 2. Getrennt vom installierten RustDesk

- `viewer::prepare("RemoteManagerIntegriert")` läuft als Erstes und legt den Programmnamen des Kerns fest. Davon hängt sein Datenordner ab:
  `%APPDATA%\RemoteManagerIntegriert\config` statt `%APPDATA%\RustDesk`. Der Name „RustDesk“ wird abgelehnt.
- Der Kern enthält keinen Code, der Dienst oder Prozesse von RustDesk anspricht (`kern/ersatz/ipc.rs`, `platform.rs`).
- ID-Server, Relay und Schlüssel stehen im Tresor und werden nur im Speicher übergeben.
- **Öffentliche RustDesk-Server werden nie benutzt.** An ihrer Stelle steht im Kern eine Adresse, die es nicht gibt.
- Der Kern speichert kein Kennwort. Ein im Tresor gespeichertes ([RUSTDESK.md](RUSTDESK.md) §1) bekommt das Fenster über die Standardeingabe. Je Gerät merkt sich der Kern in seinem Datenordner nur Anzeigeeinstellungen
  (`peers\<ID>.toml`).
- **Geräteschlüssel:** Je Gerät merkt sich der Kern den Schlüssel, mit dem es sich gemeldet hat. Kommt ein anderer, zeigt das Fenster beide Fingerabdrücke; bis zur
  Entscheidung wird nichts vom Gerät gelesen und kein Kennwort geschickt. Steht beim gespeicherten Kennwort ein Schlüssel im Tresor
  ([RUSTDESK.md](RUSTDESK.md) §1), gilt der statt des hier gemerkten. Ohne Verschlüsselung geht es nur bei Geräten ohne gemerkten Schlüssel und nach Rückfrage.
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
  Solange jemand verbunden ist, lässt sich keine weitere Anfrage annehmen, denn der Klick könnte aus der Ferne kommen.
- **Freigegeben sind nur** Bild, Maus, Tastatur und Text in der Zwischenablage. Dateien, Terminal, Tunnel, Kamera, Ton, Neustart, Eingabesperre und Privatmodus sind
  fest abgeschaltet (`OPTIONS`); Patch 03 sorgt dafür, dass auch der Server sie nicht freischalten kann.
- **Zwischenablage:** Was ein Programm als geheim kennzeichnet (Passwortverwaltungen, auch unser Hauptfenster), geht nicht zur Gegenseite.
- **Keine fremden Server:** WebRTC, IPv6- und UDP-Durchstich sind aus, denn dafür fragt RustDesk öffentliche STUN-Server. Meldungen an einen API-Server gibt es nicht.
- **Grenzen:** kein Dienst, also nur bei angemeldetem Benutzer; Anmeldebildschirm und UAC-Abfragen sind weder zu sehen noch zu bedienen, Fenster von Programmen
  mit Administratorrechten nicht zu bedienen. Im selben Netz fragt eventuell die Windows-Firewall; ohne Erlaubnis geht es über den Relay-Server.
  Unter Linux nur mit X11; Eingaben brauchen `libxdo` (Ubuntu: `libxdo3`), das Programm lädt es bei Bedarf.
- Nach einem Neustart des Servers dauert es wie bei RustDesk selbst bis zu einer halben Minute, bis der PC wieder erreichbar ist.

**Nach einem Update prüfen:** ob RustDesk neue Rechte oder Verbindungsarten kennt (`keys::OPTION_ENABLE_*`, `Connection::permission`) und ob neue Wege zu fremden
Servern dazugekommen sind (`rendezvous_mediator.rs`).

## 4. Dateien und Terminal

Beide gehen denselben Weg wie die Fernsteuerung: eigener Prozess, eigener Server, dieselbe Anmeldung. Übertragen wird mit dem Code von RustDesk
(`libs/base/src/fs.rs`, `client/io_loop.rs`); was das Gerät schickt, gilt als fremd:

- **Namen und Pfade** vom Gerät dürfen das gewählte Ziel nicht verlassen; Einträge mit Pfadteilen oder versteckten Steuerzeichen werden abgelehnt.
- **Größe:** Je Datei nimmt das Fenster höchstens das Doppelte der angekündigten Größe und 64 MB an. Vorher prüft es, ob der Platz reicht.
- **Halbe Dateien** werden bei Abbruch, Fehler oder Trennung entfernt. Unfertige Aufträge merkt sich der Kern nicht.
- **Vorhandenes** wird nie ohne Rückfrage ersetzt, gelöscht wird erst nach Bestätigung. Knöpfe der Rückfrage reagieren erst nach einem Augenblick, damit kein
  Klick trifft, der etwas anderem galt.
- **Nicht dabei:** Verknüpfungen in Ordnern (das Gerät meldet sie auch nicht), Geräte- und Pipe-Dateien, Fortsetzen nach einer Unterbrechung.

Das Terminal stellt die Ausgaben mit `alacritty_terminal` dar. `src/terminal.rs` filtert sie vorher: Zugriffe auf die Zwischenablage (OSC 52), Links,
Fenstertitel und Farbtabelle kommen nicht durch, Verlauf und Puffer sind begrenzt. Mehrzeiliges Einfügen fragt nach. Beim Schließen endet die Shell
am Gerät. Unter Windows verlangt RustDesk am Gerät für das Terminal eventuell die Anmeldung mit einem Windows-Konto; das fragt das Fenster ab.

## 5. Bauen

Gebaut wird unter Linux oder in WSL; Visual Studio und vcpkg sind nicht nötig.

Werkzeuge: `git`, `perl`, `python3`, `patch`, `cmake`, `ninja`, `make`, `nasm`, `pkg-config`, `libclang` (Ubuntu:
`sudo apt install git perl python3 patch cmake ninja-build make nasm pkg-config libclang-dev`), dazu `zig`, Rust mit
`rustup target add x86_64-pc-windows-gnu` und `cargo install --locked cargo-zigbuild`.

```bash
./build-windows-wsl.sh      # baut beim ersten Mal auch die C-Bibliotheken; Ergebnis in dist/windows; mit „mit“ nur diese Fassung, ohne Angabe auch die ohne RustDesk
```

`RM_KERN_BAU` nennt den Ordner für die C-Bibliotheken (Vorgabe `~/.cache/rm-kern`), `CARGO_BUILD_JOBS` begrenzt die gleichzeitigen
Aufgaben (Vorgabe 8; mit weniger als 16 GB Arbeitsspeicher kleiner wählen). Liegt `libclang` an einem unüblichen Ort, `LIBCLANG_PATH` setzen.

**Auf GitHub:** Ein Push auf einen Zweig `release/…` startet `.github/workflows/setups.yml`. Der Ablauf baut beide Fassungen für Windows und als Linux-Paket, führt einen Teil der
Tests unter Windows aus, baut dort die Setups und installiert sie einmal still. Sie liegen danach mit `SHA256SUMS` als Artefakt `setups` beim Lauf;
veröffentlicht wird nichts. Versionen von Rust, zig und `cargo-zigbuild` stehen am Anfang der Datei.

**Für Linux** (x86_64): `./build-linux.sh`, mit dem Compiler des Systems, ohne zig. Fehlende Pakete nennt das Skript mit dem passenden Befehl.
Es baut die C-Bibliotheken mit `kern/native/bauen.sh linux` in denselben Ordner. Auf anderen Prozessoren entsteht das Programm ohne Kern
(`cfg(rustdesk_kern)` aus `build.rs`, siehe [MODULE.md](MODULE.md)); „Verbinden“ öffnet dort den installierten RustDesk-Client.
Die C++-Einstellung in `.cargo/config.toml` braucht der Bau ab GCC 15. Wer selbst `CXXFLAGS_x86_64_unknown_linux_gnu` setzt, muss `-include cstdint` dort ergänzen.

Nur für Linux gibt es `kern/ersatz/linux.rs` (Ersatz für PulseAudio und Bildschirmaufnahme) und `kern/xdo` (lädt `libxdo` erst, wenn
jemand diesen PC steuert, damit niemand sie sonst installieren muss). Zum Bauen kommen `libxcb-shm0-dev` und `libxcb-randr0-dev` dazu.

## 6. Neue RustDesk-Version einbinden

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
6. Prüfen: `cargo test`, die Tests des Kerns und den Testaufbau (§7), zuletzt eine Sitzung mit einem eigenen Gerät.
7. `python3 tools/licenses.py`, Version des Remote Managers erhöhen, Setup bauen.

Welche Dateien bei einem Update wirklich anders sind, zeigt danach `git diff --stat kern/rustdesk`.

**Vor jedem Update prüfen:** Der Datenordner des Kerns muss getrennt bleiben. Das stellt der Test `eigener_name_und_ordner` in `viewer.rs`
sicher; schlägt er fehl, den Kern nicht starten.

## 7. Testaufbau

Ein eigener Server (`hbbs`, `hbbr`) und eine eigene Gegenstelle mit virtuellem Bildschirm in WSL, mit Testschlüsseln und ohne die
öffentlichen RustDesk-Server: siehe [`kern/test/LIESMICH.md`](../kern/test/LIESMICH.md).

- `kern/tests/kern.rs`: Name und Datenordner des Kerns, Meldungen, Bildformat, Zwischenablage nur ohne Dateien. Bauen mit den Einstellungen aus `build-windows-wsl.sh`, dann unter
  Windows starten: `cargo-zigbuild test --no-run --target x86_64-pc-windows-gnu -p rm-kern --features rm-kern/selbsttest --test kern`.
  Unter Linux: `cargo test --features selbsttest` in `kern/`.
- `kern/test/freigabe.sh` und `kern/test/dateien.sh`: Freigabe, Dateifenster und Terminalfenster von Anfang bis Ende auf virtuellen Bildschirmen (Linux).
- `kern/examples/probe.rs`: verbindet ohne Oberfläche und schreibt ein Bild; die Angaben kommen aus Umgebungsvariablen.
- Test `session_live` in `src/sessionui.rs`: das echte Sitzungsfenster mit eingespielten Mausereignissen, auf Wunsch echten
  Tastendrücken und Bildschirmfotos.
- Alle anderen Tests laufen unter Linux (`cargo test`). In WSL gebaute Testprogramme, die Dateien aus dem Projektordner lesen, schlagen unter
  Windows fehl, weil sie dort den WSL-Pfad suchen.

## 8. Bekannte Grenzen und was noch fehlt

In den ersten rund drei Sekunden nach dem Start eines Sitzungsfensters können unter Windows einzelne Tasten am Tastaturhaken vorbeigehen und beim
Fenster statt beim Gerät ankommen (gemessen, Ursache unbekannt). In der Praxis ist man dann noch beim Kennwort.

Der Kern schickt Tastenlagen, nicht Zeichen: Gerät und eigener PC brauchen dieselbe Tastaturbelegung.

Zwischenablage: Text, formatierter Text und Bilder gehen über den Code von RustDesk (`clipboard.rs`), geschaltet mit dessen Option `disable-clipboard`
je Gerät. Dateien nicht: `kern/clipboard` ist nur die Schnittstelle ohne Funktion. Vor einem neuen Verbindungsaufbau meldet `Viewer::reconnect` den
alten Lauscher ab, sonst ginge Kopiertes an die alte Verbindung – nach einem Update prüfen, ob der Name dort noch stimmt
(`CLIENT_CLIPBOARD_NAME` in `client.rs`).

Unter Linux kann eine Kopie fehlen, die weniger als etwa eine Sekunde nach der vorigen kommt; so arbeitet die übernommene Bibliothek `clipboard-master`.

Terminal: keine Mausmeldungen an Programme, und Zeichen, die keine installierte Schrift enthält, erscheinen als Kästchen.

Es fehlen: mehrere Bildschirme gleichzeitig (gezeigt wird einer, umschalten geht) und Ton. IP-Adressen und `ID@Server` als Ziel gehen nur mit dem
installierten Client.

## 9. Lizenz

RustDesk steht unter der [AGPL-3.0](../LICENSE), Copyright Purslane Ltd. und Mitwirkende. Deshalb steht auch dieses Programm als Ganzes unter
AGPL-3.0. Wer es weitergibt, muss den vollständigen Quellcode dieser Fassung mitgeben oder anbieten. „RustDesk“ ist eine Marke ihrer Inhaber und wird
hier nur genannt, um die Verbindungsart zu beschreiben; Logo und Symbole sind nicht enthalten.
