# RustDesk-Anbindung

Verbindungen vom Typ RustDesk starten den **installierten Original-Client**; Geräteliste und Adressbücher kommen über die API des
RustDesk-Servers (Pro). In diesem Projekt steckt kein RustDesk-Quellcode: Es wird nur das fertige Programm aufgerufen.

## 1. Tresor

Neue Felder, jeweils am Ende (Aufbau sonst wie in [SYNC.md](SYNC.md)):

| Element | Inhalt |
|---|---|
| `Connection/Type` | zusätzlich `RustDesk`; `Host` ist dann die RustDesk-ID ohne Leerzeichen, `Port` 0, keine Zugangsdaten |
| `Connection/Server` | nur bei übernommenen Geräten: `Id`, `Guid`, `Name`, `Notes` – Stand des Servers beim letzten Abgleich (§3.3) |
| `RustDeskServer`, `RustDeskToken`, `RustDeskAllowHttp` | Adresse, API-Token, „unverschlüsselt erlaubt“ (`1` oder leer); gehören beim Zusammenführen zu den Einstellungen (`SettingsModified`) |

Damit kein anderes Programm diese Felder beim Speichern verliert, haben Datei und Inhalt eigene Kennungen: Wurzelelement
`RemoteManagerRustDeskVault` bzw. `RemoteManagerRustDeskData`, und die Prüfsumme (MAC) beginnt mit `RMRD1`. Der Remote Manager
ohne RustDesk lehnt die Datei ab, und dieses Programm lehnt dessen Datei ab – außer zur Übernahme, die sie nur liest.

**Erlaubte IDs:** Buchstaben ohne Umlaute, Ziffern und `. - _ : [ ] @`, höchstens 200 Zeichen, nicht mit `-` oder `@` am Anfang.
Der Client setzt die ID ungeprüft in eine Adresse ein; `?`, `&`, `=`, `/` oder `%` könnten dort weitere Angaben einschleusen.
Geräte mit anderen IDs lässt auch die Geräteliste aus.

## 2. Start des Clients

| Aktion | Aufruf |
|---|---|
| Verbinden | `rustdesk --connect <ID>` |
| Dateien | `rustdesk --file-transfer <ID>` |
| Terminal | `rustdesk --terminal <ID>` (ab Client 1.4.3; ältere Clients kennen es nicht) |

- **Nie ein Kennwort:** `--password` stünde in der Prozessliste. RustDesk fragt selbst, oder das Gerät bestätigt die Verbindung.
- **Pfad:** der eingestellte, sonst automatisch gesucht. Windows: Installationsordner aus der Registrierung, `Program Files`,
  `PATH`. Linux: `/usr/bin`, `/usr/share/rustdesk`, `PATH`, Flatpak. Ein falsch eingestellter Pfad ist ein Fehler, es wird dann kein
  anderer Client gestartet. Die Einstellung steht in `rustdesk-client.txt` im lokalen Ordner, also je Rechner und nicht im Tresor.
- Läuft RustDesk schon, übernimmt es den Auftrag, und der neue Prozess endet sofort. Ob die Verbindung zustande kam, erfährt der
  Remote Manager deshalb nicht; die Meldung sagt nur, dass RustDesk gestartet wurde.

## 3. Server

### 3.1 Zugang
Adresse der API (`https://…`; ohne Reverse-Proxy `http://<Server>:21114`) und ein Token aus der Web-Konsole. Es genügt das Recht
**Lesen** für Geräte und Adressbuch. `http://` geht nur zum eigenen Rechner oder nach ausdrücklicher Bestätigung, denn Token und
Geräteliste gingen sonst lesbar durchs Netz.

Das Token steht verschlüsselt im Tresor und geht als Kopfzeile `Authorization: Bearer …` über die Standardeingabe an `curl`, nie über
eine Befehlszeile. Wiederholt der Server es in einer Fehlermeldung, wird es dort durch „…“ ersetzt.

### 3.2 Abfragen (nur `GET`)
| Abfrage | Benutzt wird |
|---|---|
| `/api/devices?current=<n>&pageSize=100` | `id`, `guid`, `info.device_name`, `info.username`, `info.os`, `device_group_name`, `note`, `last_online` |
| `/api/ab/personal` | `guid` des eigenen Adressbuchs |
| `/api/ab/shared/profiles?current=<n>&pageSize=100` | `guid`, `name` |
| `/api/ab/peers?ab=<guid>&current=<n>&pageSize=100` | `id`, `alias`, `hostname`, `username`, `platform`, `note`, `tags` |

- Grundlage sind die Dokumentation und die öffentlichen Skripte von RustDesk. Die Geräteliste braucht Server Pro ab 1.3.1, die
  Adressbücher mit Token ab 1.6.5.
- Liefert der Server kleinere Seiten als gewünscht, wird weitergelesen, bis `total` erreicht ist.
- Adressbücher können Kennwörter enthalten (`password`, `hash`). Sie werden nicht ausgewertet, die Antwort wird im Speicher
  überschrieben.
- Fehlt nur für einen Teil das Recht oder die Unterstützung, erscheint der Rest mit einem Hinweis. Weiterleitungen werden nicht
  befolgt, damit das Token nicht an eine andere Adresse geht.

### 3.3 Übernehmen und abgleichen
- Ein Gerät aus mehreren Quellen erscheint einmal. Name: Alias aus dem Adressbuch, sonst Rechnername, sonst ID.
- **Keine Doppelten:** Ein Gerät gilt als vorhanden, wenn eine Verbindung seine ID oder seine Server-Kennung (`guid`) trägt, auch
  wenn sie von Hand angelegt wurde.
- **Abgleich:** ID, Name und Notizen folgen dem Server nur, solange sie noch dem Stand in `Connection/Server` entsprechen. Was
  hier geändert wurde, bleibt. Der Ordner wird nur beim Übernehmen gesetzt.
- Von Hand angelegte Verbindungen merken sich beim ersten Abgleich den Serverstand; ihre Angaben ändern sich dabei nicht.
- Wer Art oder ID einer übernommenen Verbindung ändert, löst sie vom Server.
- Gelöscht wird nie etwas. Nennt der Server ein Gerät nicht mehr, steht das nur in der Meldung.

## 4. Tests

- `tools/mock_rustdesk.py`: Simulator mit Token-Prüfung, kleinen Seiten, fehlenden Rechten, alten Versionen, Fehlertexten, die das Token
  wiederholen, und Köder-Kennwörtern in den Adressbüchern. Er zeichnet alle Aufrufe auf; die Tests prüfen, dass es nur `GET` waren.
- `tests/rustdesk.rs`: Bibliothek und Kommandozeile gegen den Simulator; Start mit einem Platzhalterprogramm, das seine Argumente
  aufschreibt.

**Nicht geprüft** (Stand 22.12.2026) sind ein echter Server und eine echte Sitzung. Die Dokumentation lässt offen: die größte erlaubte
Seitengröße, den Inhalt von 401-/403-Antworten, ob es einen Online-Status gibt (das Programm zeigt nur „zuletzt gemeldet“) und
welche geteilten Adressbücher ein Token sieht.
