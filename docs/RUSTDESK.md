# RustDesk-Anbindung

„Verbinden“, „Dateien“ und „Terminal“ öffnen unter Windows und Linux (x86_64) eingebaute Fenster, beschrieben in [KERN.md](KERN.md). Hier stehen die Felder im
Tresor, der Start des **installierten Clients** (auf Wunsch und für Geräte mit IP-Adresse oder `ID@Server`) sowie Geräteliste und Adressbücher über die API des
RustDesk-Servers (Pro).

## 1. Tresor

Neue Felder, jeweils am Ende (Aufbau sonst wie in [SYNC.md](SYNC.md)):

| Element | Inhalt |
|---|---|
| `Connection/Type` | zusätzlich `RustDesk`; `Host` ist dann die RustDesk-ID ohne Leerzeichen, `Port` 0, keine Zugangsdaten |
| `Connection/Server` | nur bei übernommenen Geräten: `Id`, `Guid`, `Name`, `Notes` – Stand des Servers beim letzten Abgleich (§3.3) |
| `RustDeskServer`, `RustDeskToken`, `RustDeskAllowHttp` | Adresse, API-Token, „unverschlüsselt erlaubt“ (`1` oder leer); gehören beim Zusammenführen zu den Einstellungen (`SettingsModified`) |
| `RustDeskIdServer`, `RustDeskRelayServer`, `RustDeskKey`, `RustDeskAlwaysRelay` | eigener Server für die eingebaute Sitzung: Adresse, Relay (leer = wie Adresse), öffentlicher Schlüssel, „immer über Relay“ (`1` oder leer); ebenfalls Einstellungen |
| `Connection/Options/Setting` mit `Key="rustdesk-password"` | gespeichertes Kennwort des Geräts, seit 0.12.0, nur auf Wunsch: `<ID> <öffentlicher Schlüssel des Servers> <Kennwort>` |
| `Connection/Options/Setting` mit `Key="rustdesk-password-info"` | Angaben dazu, seit 0.12.1: `<ID> <zuletzt geändert, UTC> <Schlüssel des Geräts>`, der Schlüssel als Fingerabdruck und leer, solange er nicht bekannt ist. Bleibt auch nach dem Entfernen des Kennworts stehen ([SYNC.md](SYNC.md) §3) |

**Gespeichertes Kennwort.** Es steht bei den Einstellungen der Verbindung und nicht in einem eigenen Element, weil frühere Versionen und die Fassung ohne
RustDesk dort auch unbekannte Einträge beim Speichern und Abgleichen behalten. Der Wert ist im Tresor wie alles andere verschlüsselt. Er gilt nur, solange ID
und Serverschlüssel dieselben sind; hat eine frühere Version die ID geändert, wird er nicht benutzt. Der installierte Client bekommt ihn nie.

**Schlüssel des Geräts.** Nach der ersten Anmeldung steht beim Kennwort, zu welchem Gerät es gehört. Jeder PC mit diesem Tresor schickt es dann von selbst nur an
dieses Gerät; meldet sich unter der ID ein anderes, fragt das Fenster wie bei jedem geänderten Schlüssel. Ist der Schlüssel weder im Tresor noch auf dem PC
vermerkt, fragt das Fenster vorher und zeigt den Fingerabdruck. Vertraut der Nutzer einem neuen Schlüssel und klappt die Anmeldung, ersetzt er den alten. Das
Sitzungsfenster meldet ihn über seine Standardausgabe an das Hauptprogramm; ist das schon beendet, wird er beim nächsten Mal nachgetragen. Version 0.12.0 liest das
Kennwort weiter und behält den zweiten Eintrag, ohne ihn auszuwerten.

Damit kein anderes Programm diese Felder beim Speichern verliert, haben Datei und Inhalt eigene Kennungen: Wurzelelement
`RemoteManagerIntegriertVault` bzw. `RemoteManagerIntegriertData`, und die Prüfsumme (MAC) beginnt mit `RMRI1`. Der Remote Manager
ohne RustDesk lehnt die Datei ab, und dieses Programm lehnt dessen Datei ab – außer zur Übernahme, die sie nur liest.

**Erlaubte IDs:** Buchstaben ohne Umlaute, Ziffern und `. - _ : [ ] @`, höchstens 200 Zeichen, nicht mit `-` oder `@` am Anfang.
Der Client setzt die ID ungeprüft in eine Adresse ein; `?`, `&`, `=`, `/` oder `%` könnten dort weitere Angaben einschleusen.
Geräte mit anderen IDs lässt auch die Geräteliste aus.

## 2. Start des installierten Clients

Nötig ist er nur noch für „Im installierten RustDesk öffnen“, für „Dateien“ und „Terminal“ zu einer IP-Adresse oder `ID@Server` und auf Prozessoren ohne
eingebauten Kern (dort für alles). Welches Programm eine Aktion öffnet, entscheidet `session::kind_for`.

| Aktion | Aufruf |
|---|---|
| „Im installierten RustDesk öffnen“, ohne eingebauten Kern auch „Verbinden“ | `rustdesk --connect <ID>` |
| Dateien (IP-Adresse, `ID@Server`) | `rustdesk --file-transfer <ID>` |
| Terminal (IP-Adresse, `ID@Server`) | `rustdesk --terminal <ID>` (ab Client 1.4.3; ältere Clients kennen es nicht) |

- **Nie ein Kennwort:** `--password` stünde in der Prozessliste. RustDesk fragt selbst, oder das Gerät bestätigt die Verbindung.
- **Pfad:** der eingestellte, sonst automatisch gesucht. Windows: Installationsordner aus der Registrierung, `Program Files`,
  `PATH`. Linux: `/usr/bin`, `/usr/share/rustdesk`, `PATH`, Flatpak. Ein falsch eingestellter Pfad ist ein Fehler, es wird dann kein
  anderer Client gestartet. Die Einstellung steht in `rustdesk-client.txt` im lokalen Ordner, also je Rechner und nicht im Tresor.
- Läuft RustDesk schon, übernimmt es den Auftrag, und der neue Prozess endet sofort. Ob die Verbindung zustande kam, erfährt der
  Remote Manager deshalb nicht; die Meldung sagt nur, dass RustDesk gestartet wurde.

### Eigene ID

Ist dieser PC über den Remote Manager selbst freigegeben ([KERN.md §3](KERN.md)), zeigt er dessen ID und Einmalkennwort. Sonst, falls vorhanden, die ID des installierten RustDesk:

`rustdesk --get-id` gibt die ID dieses Rechners aus; höchstens 10 s, danach wird der gestartete Prozess beendet. Gefragt wird beim ersten Anzeigen der
Hauptseite und beim Öffnen des Eintrags „ID …“ links unten, nie bei ausgeschaltetem RustDesk. Die ID wird nicht gespeichert, das Einmalkennwort nicht gelesen:
RustDesk gibt es über seine interne Verbindung nur dem eigenen Programm (Prüfung der Programmdatei, `src/ipc/auth.rs`), und das bleibt so. RustDesk
gleicht bei dieser Abfrage wie beim Öffnen seines Fensters die ID in den Benutzereinstellungen mit seinem Dienst ab.

## 3. Server

### 3.1 Zugang
Adresse der API (`https://…`; ohne Reverse-Proxy `http://<Server>:21114`) und ein Token. Drei Wege führen dazu:

| Weg | Abfragen |
|---|---|
| im Browser (OpenID Connect, z. B. Keycloak) | `GET /api/login-options` nennt die Dienste, `POST /api/oidc/auth` liefert die Anmeldeseite, `GET /api/oidc/auth-query` alle 2 Sekunden (höchstens 10 Minuten) das Ergebnis |
| Benutzername und Kennwort | `POST /api/login`; das Kennwort wird nicht gespeichert |
| Token aus der Web-Konsole | nur Server Pro; das Recht **Lesen** für Geräte und Adressbuch genügt |

- Bei der Anmeldung nennt sich das Programm `remote-manager` statt einer RustDesk-ID, denn der sctgdesk-server ordnet das genannte Gerät dem
  Benutzer zu. Der Name dieses Rechners wird nicht übermittelt.
- Eine Anmeldeseite ohne `https` wird nicht geöffnet (außer auf dem eigenen Rechner).
- Der sctgdesk-server verknüpft Konten über die **bestätigte E-Mail-Adresse** des Anmeldedienstes (ältere Fassungen über den Namen). Fehlt sie oder ist
  das Konto nicht freigeschaltet, zeigt der Browser trotzdem „OK“, und das Programm wartet vergeblich.
- Kontoanmeldungen mit zusätzlichem Code (Server Pro) kann das Programm nicht.

 `http://` geht nur zum eigenen Rechner oder nach ausdrücklicher Bestätigung, denn Token und
Geräteliste gingen sonst lesbar durchs Netz.

Das Token steht verschlüsselt im Tresor und geht als Kopfzeile `Authorization: Bearer …` über die Standardeingabe an `curl`, nie über
eine Befehlszeile. Wiederholt der Server es in einer Fehlermeldung, wird es dort durch „…“ ersetzt.

### 3.2 Abfragen (nur lesend)
| Abfrage | Benutzt wird |
|---|---|
| `/api/devices?current=<n>&pageSize=100` | `id`, `guid`, `info.device_name`, `info.username`, `info.os`, `device_group_name`, `note`, `last_online` |
| `/api/ab/personal` | `guid` des eigenen Adressbuchs |
| `/api/ab/shared/profiles?current=<n>&pageSize=100` | `guid`, `name` |
| `/api/ab/peers?ab=<guid>&current=<n>&pageSize=100` | `id`, `alias`, `hostname`, `username`, `platform`, `note`, `tags` |

**sctgdesk-server:** Er kennt `/api/devices` nicht (404). Dann wird `GET /api/peers` gelesen (`info.hostname`, `info.username`, `info.os`,
`last_online`), und die drei Adressbuch-Abfragen gehen als `POST`, weil er sie nur so beantwortet. Wer dort kein Administrator ist, sieht nur Geräte, an denen
sich jemand aus den für ihn sichtbaren Gruppen mit dem RustDesk-Client angemeldet hat.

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

### 3.4 Online oder zuletzt online
Liste, Detailbereich und Geräteliste zeigen, ob ein Gerät gerade am Server angemeldet ist, sonst, wann es sich zuletzt gemeldet hat (`src/rdonline.rs`,
`src/online.rs`).

| Angabe | Quelle |
|---|---|
| online / offline | ID-Server aus „Einstellungen → RustDesk“, alle 30 Sekunden: `OnlineRequest` mit den IDs über TCP an den Port unter dem des ID-Servers (üblich 21115), so fragt auch RustDesk selbst. Angemeldet heißt: in den letzten 30 Sekunden gemeldet |
| zuletzt online | `last_online` der Geräteliste (§3.2), nur wenn ein Gerät offline ist und der Zugang eingerichtet ist, höchstens alle 10 Minuten. War das Gerät hier später noch online, zählt dieser Zeitpunkt; er ist bis zum Sperren oder Beenden bekannt |

- **Unbekannt ist nicht offline:** Antwortet der ID-Server nicht, ist die Antwort beschädigt oder älter als 90 Sekunden, steht dort nichts. Dasselbe gilt für
  IP-Adressen und `ID@Server`, die der eigene Server nicht kennt. Eine RustDesk-ID, die es dort nicht gibt (z. B. ein Tippfehler),
  meldet er allerdings wie ein ausgeschaltetes Gerät: Sie erscheint als offline.
- Gefragt wird nur bei entsperrtem Tresor und nicht, solange das Fenster minimiert ist, und nie bei den öffentlichen RustDesk-Servern. Gespeichert wird nichts.
- Diese Abfrage kennt bei RustDesk weder Anmeldung noch Verschlüsselung. Wer im Netz mitliest, sieht die IDs, und wer die Antwort fälscht, kann die
  Anzeige verfälschen. Sie ist deshalb nur ein Hinweis: „Verbinden“ geht immer, geprüft wird das Gerät erst dort.
- Zeiten vor 2020 und in der Zukunft zählen als unbekannt. Der sctgdesk-server nennt den 16.11.2011, solange sich ein Gerät noch nie gemeldet hat.

## 4. Tests

- `tools/mock_rustdesk.py`: Simulator mit Token-Prüfung, kleinen Seiten, fehlenden Rechten, alten Versionen, Fehlertexten, die das Token
  wiederholen, Köder-Kennwörtern in den Adressbüchern und dem Verhalten des sctgdesk-servers. Er zeichnet alle Aufrufe auf; die Tests prüfen, dass nur
  gelesen wurde.
- `tests/rustdesk.rs`: Bibliothek und Kommandozeile gegen den Simulator; Start mit einem Platzhalterprogramm, das seine Argumente
  aufschreibt.

- `online_live` in `src/rdonline.rs` (von Hand): Online-Abfrage gegen einen echten ID-Server, z. B. den aus `kern/test`.
- `free_server_live` in `tests/rustdesk.rs` (von Hand): Anmeldung und Listen gegen einen echten sctgdesk-server auf dem eigenen Rechner.

Am 22.12.2026 geprüft gegen den sctgdesk-server, Quellstand `fe914ab`, auf dem eigenen Rechner: Anmeldung im Browser über einen nachgestellten
OpenID-Connect-Dienst, Anmeldung mit Kennwort, falsches Kennwort und Token, Geräteliste, eigenes und geteiltes Adressbuch.

**Nicht geprüft** (Stand 22.12.2026) sind ein echtes Keycloak, ältere Fassungen des sctgdesk-servers und die API eines echten Servers Pro. Dessen Dokumentation lässt offen: die größte erlaubte
Seitengröße, den Inhalt von 401-/403-Antworten, ob sie selbst einen Online-Status liefert (das Programm fragt dafür den ID-Server) und
welche geteilten Adressbücher ein Token sieht.
