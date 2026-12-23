# Automatisierung

Der Remote Manager Integriert soll von KI-Agenten und Skripten bedienbar sein, ohne dass ein Mensch Dialoge bestätigen muss:
über eine **Kommandozeile** (JSON) und über **UI Automation** (UIA). Tresorformat und Zusammenführen stehen in
[SYNC.md](SYNC.md), alles zu RustDesk in [RUSTDESK.md](RUSTDESK.md).

## 1. Gemeinsames Schreiben am Tresor (GUI und CLI zugleich)

Die Einzelinstanz-Sperre gilt nur zwischen Fenstern. Die CLI darf neben einem offenen Fenster arbeiten – ohne dass
Änderungen verloren gehen. Dafür gelten für **jeden** Schreiber (Fenster wie CLI):

1. **Schreibsperre** für die Dauer von „lesen → zusammenführen → schreiben“:
   Windows: benannter Mutex `Local\RemoteManagerIntegriert-write-<InstanzId>` (InstanzId wie beim Einzelinstanz-Mutex: SHA-256 des
   Tresorpfads in Kleinbuchstaben, erste 6 Bytes als Hex in Großbuchstaben). Linux: Dateisperre auf
   `<lokaler Ordner>/write-<TresorId>.lock`. Höchstens 10 s warten, sonst Fehler `busy`.
2. Unter der Sperre die Datei lesen. Weicht ihr Inhalt von dem ab, was dieser Schreiber zuletzt geladen oder geschrieben
   hat (Vergleich des Dateitexts), hat ein anderer geschrieben: mit dem eigenen Schlüssel öffnen und nach SYNC.md §3
   zusammenführen (`merge(eigener Stand, Datei)`), dann schreiben. Lässt sich die Datei mit dem eigenen Schlüssel nicht
   öffnen (Master-Passwort wurde anderswo geändert): **nicht überschreiben**, Fehler melden.
3. Geschrieben wird wie bisher (Datei daneben, dann ersetzend umbenennen).

**Fenster lädt nach:** alle 2 s und beim Aktivieren prüft das Fenster Änderungszeit und Größe der Tresordatei. Hat sie
sich geändert und war es nicht das eigene Schreiben, liest es sie unter der Schreibsperre, führt zusammen (ohne zu
schreiben, wenn das Ergebnis dem Dateiinhalt entspricht), zeigt den neuen Stand an und merkt für die Abgleichsziele
`Pending=true` vor. In offenen Bearbeitungsdialogen gilt: übernommen wird nur, was der Benutzer dort geändert hat.

## 2. Kommandozeile

Programm: `remote-manager-integriert-cli`. Die Befehle und Ausgaben des Remote Managers ohne RustDesk (`remote-manager-cli`) gelten
unverändert; dazu kommen der Typ `rustdesk` und die Befehle `list|import|sync rustdesk`.

- **Tresor:** Standard wie das Fenster (`%APPDATA%\RemoteManagerIntegriert\vault.rmv` bzw. `~/.config/remote-manager-integriert/vault.rmv`);
  mit `--vault <pfad>` (vor dem Befehl) ein anderer.
- **Entsperren:** zuerst die Auto-Entsperrung dieses Tresors (wie das Fenster); sonst das Master-Passwort aus der
  Umgebungsvariablen `RM_MASTER_PASSWORD`. Sonst Fehler `locked`. Passwörter stehen nie auf der Kommandozeile.
- **Ausgabe:** genau ein JSON-Objekt auf stdout, UTF-8 ohne BOM, eine Zeile, Zeilenende `\n`.
  Erfolg: `{"ok":true, …}`. Fehler: `{"ok":false,"error":{"code":"<code>","message":"<deutscher Text>"}}`.
- **Exit-Codes:** 0 Erfolg · 1 allgemeiner Fehler (`error`, auch Ein-/Ausgabe) · 2 falscher Aufruf (`usage`) ·
  3 Tresor nicht zu entsperren (`locked`, auch „Tresor fehlt“ → `no_vault`) · 4 nicht gefunden (`not_found`) ·
  5 mehrdeutig (`ambiguous`) · 6 noch in Benutzung (`in_use`) · 7 Schreibsperre nicht bekommen (`busy`).
- **Nie in der Ausgabe:** Kennwörter, Passphrasen, private Schlüssel, das API-Token des RustDesk-Servers. Von Schlüsseln nur der Fingerabdruck.
- **Vor jeder Änderung** legt die CLI unter der Schreibsperre eine Sicherung an:
  `Sicherungen\<tresorname>-cli-<JJJJMMTT-HHMMSS>.rmv` (die 20 neuesten bleiben). Ihr Pfad steht als `"backup"` in der
  Antwort. Beim Wechsel des Master-Passworts werden diese automatischen Sicherungen wie die Tagessicherungen entfernt;
  die mit `backup` angelegten nicht.
- Änderungen setzen `Modified` bzw. Löschmarken wie das Fenster (SYNC.md §1) – sie wandern also beim Abgleich mit.

### 2.1 Auswahl `<name|id>` bzw. `<bezeichnung|id>`
Zuerst genaue Id; sonst der Name (Verbindung) bzw. die Bezeichnung (Zugangsdaten) ohne Rücksicht auf Groß-/Kleinschreibung,
ganzer Text. Kein Treffer → `not_found`. Mehrere → `ambiguous`, die Meldung nennt die Ids.

### 2.2 Objekte in der Ausgabe
Verbindung:
```json
{"id":"…","name":"…","type":"rdp|ssh|rustdesk","host":"…","port":3389,"folder":"A / B","notes":"…","lastUsed":"…|null",
 "credential":{"mode":"default|none|fixed","id":"…|null","label":"…|null"}}
```
`port` ist der wirksame Port (Standard 3389/22, wenn keiner gesetzt ist). `credential.label` ist bei `default` die
Bezeichnung der aktuell als Standard hinterlegten Anmeldung (oder `null`).
Bei `rustdesk` ist `host` die RustDesk-ID ohne Leerzeichen, `port` ist `null`, `credential.mode` ist `none`, und am Ende steht
zusätzlich `"fromServer":true|false` (mit einem Gerät des RustDesk-Servers verknüpft).

Gerät vom RustDesk-Server:
```json
{"id":"100200301","name":"…","hostName":"…","user":"…","os":"…","group":"…","addressBooks":["…"],"tags":["…"],"notes":"…",
 "lastOnline":"…|null","connection":"…|null"}
```
`connection` ist die Id der Verbindung, die es für dieses Gerät schon gibt.

Zugangsdaten:
```json
{"id":"…","label":"…","user":"…","domain":"…","hasPassword":true,"hasKey":false,"keyFile":"…",
 "keyFingerprint":"SHA256:…|\"\"","source":"local|bitwarden|passbolt","sourceId":"…|null","assigned":2,"defaultFor":["rdp","ssh"]}
```
`source`/`sourceId`: Kennwort aus einem Passwortmanager ([PASSWORTMANAGER.md](PASSWORTMANAGER.md)).
`assigned` = fest zugeordnete Verbindungen. `keyFingerprint` = SHA-256 des öffentlichen Schlüssels (Base64 ohne
Auffüllung, mit Vorsatz `SHA256:`), leer wenn keiner im Tresor liegt.

### 2.3 Befehle
| Befehl | Wirkung | Antwort (zusätzlich zu `ok`) |
|---|---|---|
| `status` | nichts ändern | `vault`, `autoUnlock`, `connections`, `credentials`, `folders` (Anzahlen) |
| `list connections [--folder <pfad>]` | Ordner samt Unterordnern | `connections: […]` |
| `list credentials` | | `credentials: […]` |
| `list folders` | | `folders: ["A","A / B",…]` |
| `add connection --type ssh\|rdp\|rustdesk --name <n> --host <h\|RustDesk-ID> [--port <p>] [--folder "<A / B>"] [--credential "<bezeichnung\|id>" \| --credential-none] [--notes <t>]` | ohne `--credential`: Standard-Anmeldung | `connection`, `backup` |
| `set connection <name\|id> [--name <n>] [--host <h>] [--port <p>] [--folder <pfad>] [--credential "<bezeichnung\|id>" \| --credential-default \| --credential-none] [--notes <t>]` | nur angegebene Felder; `--port 0` = Standardport | `connection`, `backup` |
| `list rustdesk [--search <t>]` | Geräte und Adressbücher vom Server lesen; nichts ändern | `devices: […]`, `complete`, `warnings: […]` |
| `import rustdesk --all \| --id <RustDesk-ID> [--folder <pfad>] [--subfolders]` | als Verbindungen anlegen, vorhandene auslassen; `--subfolders`: je Gerätegruppe bzw. Adressbuch | `connections: […]` (die neuen), `skipped`, `warnings`, `backup` |
| `mcp` | MCP-Server über Standardein-/ausgabe, läuft bis zum Ende der Eingabe; einziger Befehl ohne JSON-Ergebniszeile ([CLAUDE-ZUGRIFF.md](CLAUDE-ZUGRIFF.md)) | – |
| `sync rustdesk` | übernommene Verbindungen auffrischen ([RUSTDESK.md](RUSTDESK.md) §3.3) | `updated`, `missing: ["<Name>",…]`, `complete`, `warnings`, `backup` |
| `delete connection <name\|id>` | mit Löschmarke | `deleted: {"id","name"}`, `backup` |
| `add credential --label <l> --user <u> [--domain <d>] [--key-file <pfad>] [--password-stdin \| --bitwarden <id> \| --passbolt <id>]` | Kennwort nur über stdin (eine Zeile); `--key-file` wird nur verknüpft; mit `--bitwarden`/`--passbolt` ist `--user` freiwillig | `credential`, `backup` |
| `add credential … --bitwarden <id>` bzw. `--passbolt <id>`, `set credential <bezeichnung\|id> …`, `list bitwarden`, `list passbolt` | Passwortmanager, siehe [PASSWORTMANAGER.md](PASSWORTMANAGER.md) §6 | `credential`, `backup` bzw. `entries` |
| `delete credential <bezeichnung\|id> [--force]` | ohne `--force` Fehler `in_use`, wenn `assigned > 0`; mit `--force` nutzen diese Verbindungen danach den Standard | `deleted: {"id","label","assigned"}`, `backup` |
| `backup` (auch `export`) | Kopie `Sicherungen\<tresorname>-<JJJJMMTT-HHMMSS>.rmv` | `backup` |

Prüfungen wie im Fenster: Host (nur Zeichen von Hostnamen/IPs) bzw. RustDesk-ID ([RUSTDESK.md](RUSTDESK.md) §1), Port 0–65535, Ordner normalisiert, Bezeichnung und
Name nicht leer.

### 2.4 Einzelheiten
- **Aufruf:** nur `--option wert` (kein `--option=wert`), `--vault` nur vor dem Befehl. Unbekannte Optionen, fehlende
  Pflichtangaben, mehr als eine der `--credential…`-Optionen und jeder Prüffehler (Host, Port, leerer Name) → `usage`.
  Fehlermeldungen wiederholen nie Optionswerte.
- **Reihenfolge:** Fehlt die Tresordatei → `no_vault`. Sonst entsperrt jeder Befehl zuerst (auch `status` und `backup`).
  Wurde der Tresor zwischen Entsperren und Schreiben unter ein anderes Master-Passwort gestellt → `locked`, nichts wird
  geschrieben. Die CLI erhöht nie die PBKDF2-Runden eines alten Tresors (das sperrte ein offenes Fenster aus).
- **`set connection`** ohne Feldangabe → `usage`; mit Feldangabe wird immer geschrieben und `Modified` gesetzt.
- **RustDesk ausgeschaltet** („RustDesk verwenden“ abgewählt): `list rustdesk`, `import rustdesk`, `sync rustdesk` und
  `add connection --type rustdesk` → `error`; `list connections` und `status` lassen RustDesk-Verbindungen aus.
- **RustDesk:** `--port` und die `--credential…`-Optionen gibt es dort nicht → `usage`. Leerzeichen in der ID sind erlaubt und
  werden entfernt. Adresse und Token kommen immer aus dem Tresor, es gibt dafür keine Option; anmelden geht nur im Fenster. Nicht eingerichtet, nicht erreichbar
  oder Token abgelehnt → `error`; `import … --id` mit unbekannter ID → `not_found`. `complete:false` heißt, dass ein Teil nicht
  gelesen werden konnte (`warnings` nennt ihn); `missing` ist dann leer. Gibt es nichts zu ändern, wird nicht geschrieben und
  `backup` fehlt. Der Server wird vor der Schreibsperre abgefragt. Sitzungen startet die Kommandozeile nicht.
- **Port:** der Standardport des Typs wird als 0 gespeichert, die Ausgabe zeigt den wirksamen Port. `--type` ohne
  Rücksicht auf Groß-/Kleinschreibung.
- **`lastUsed`:** UTC `JJJJ-MM-TTTHH:MM:SS.ffffffZ` oder `null` (nie verbunden).
- **`credential`:** bei `default` stehen `id` und `label` der aktuell als Standard hinterlegten Anmeldung (oder `null`),
  bei `none` beide `null`.
- **`hasKey`:** Schlüssel im Tresor oder Schlüsseldatei verknüpft. `keyFingerprint` nur für einen im Tresor liegenden
  öffentlichen Schlüssel, sonst leer. `--key-file` wird wie angegeben gespeichert (nicht gelesen, nicht geprüft).
- **`--password-stdin`:** UTF-8, erste Zeile, höchstens 4096 Bytes, ein BOM wird entfernt. Ohne die Option wird stdin
  nicht gelesen.
- **Sicherungen:** fällt eine automatische Sicherung in dieselbe Sekunde wie die vorige, bleibt die vorhandene stehen
  (sie enthält den älteren Stand). `backup` wartet stattdessen auf eine freie Sekunde.
- **JSON:** Umlaute als UTF-8. `list connections` in der Reihenfolge des Tresors, `list folders` sortiert wie im Baum.
- **Texte** werden gespeichert wie angegeben; nur der Host wird von Leerzeichen am Rand befreit und der Ordner
  normalisiert. Fehlermeldungen wiederholen keine Angaben des Aufrufs (auch nicht den gesuchten Namen).
- **Zeitstempel:** Eine Änderung an einem vorhandenen Eintrag bekommt `Modified = max(jetzt, bisheriges Modified + 1 µs)`,
  eine Löschmarke entsprechend `When` – sonst verlöre sie beim Zusammenführen gegen einen Stand von einem Rechner, dessen
  Uhr vorgeht. Das gilt genauso für das Fenster.
- **Grenzen:** Hält ein Programm mit höheren Rechten die Schreibsperre, gilt sie für andere als belegt (warten, dann
  `busy`). Die Sperre hängt an der Schreibweise des Tresorpfads: derselbe Tresor über zwei verschiedene Pfade (Laufwerk
  und UNC, Verknüpfung, Kurzname) sperrt sich nicht gegenseitig – immer denselben Pfad verwenden. Der Mutex `Local\…` gilt je Windows-Sitzung – eine CLI in einer anderen Sitzung (Dienst, SSH) teilt die
  Sperre nicht mit dem Fenster. Das Fenster erkennt Änderungen an Änderungszeit und Größe; beim Speichern wird immer der
  ganze Dateitext verglichen, es geht also nichts verloren, die Anzeige kann aber eine Änderung später nachziehen.

## 3. UI Automation

1. **Kein Dialog blockiert den Aufrufer.** Ein Klick (auch per UIA `Invoke`) kehrt sofort zurück; Rückfragen,
   Meldungen, Unterdialoge und Dateidialoge öffnen sich danach. (Dialoge sind Teil des nächsten Bilds.)
2. **Rückfragen und Meldungen** sind eigene Fenster/Dialoge mit Titel, dem Text als lesbarem Element und Knöpfen mit den
   Namen „Ja“/„Nein“ bzw. „OK“/„Abbrechen“. Der Text nennt das betroffene Objekt, z. B.
   `Zugangsdaten „m.muster (Schlüssel)“ löschen? 0 Verbindungen zugeordnet.`
3. **Feste AutomationId und Name** für jedes Bedienelement (egui/AccessKit: `author_id` + Beschriftung). Listen geben ihren
   Inhalt samt Spalten her (Name, Ordner, Host, Typ, Anmeldung).
4. Dialoge sind Teil des Fensters (kein eigenes Fenster-Element); ihr Titel trägt die Id `lblDialogTitle`. Listeneinträge heißen
   `credItem:<Id>`, `connItem:<Id>`, `deviceItem:<RustDesk-ID>` und `treeFolder:<Pfad>`, Reiter `tab:<Name>`. `btnConnect`, `btnEdit`,
   `btnDuplicate` und `btnDelete` stehen im Detailbereich und sind erst da, wenn eine Verbindung gewählt ist (vorher den Eintrag
   `connItem:<Id>` auswählen); `btnFiles` und `btnTerminal` nur bei RustDesk.
5. Sitzungs-, Datei- und Terminalfenster sind eigene Prozesse mit eigenen Kennungen. Im Dateifenster enden die Ids je Seite auf `Local` oder `Remote`
   (`rowLocal`, `rowRemote`); welcher Eintrag es ist, sagt der Name. Der Inhalt des Terminals selbst ist nicht als Text auslesbar.

Die vollständige Liste der AutomationIds steht im [README](../README.md).

## 4. Tests
- CLI: jeder Befehl gegen eine **Kopie** eines Tresors (nie den echten), dazu: gleichzeitiges Schreiben von Fenster/zweitem
  Schreiber (Zusammenführen statt Überschreiben), Sperre `busy`, `in_use`/`--force`, keine Geheimnisse in der Ausgabe.
- RustDesk: `list`, `import` und `sync` gegen `tools/mock_rustdesk.py`, das Token in keiner Ausgabe.
- UIA: Zugangsdaten öffnen, Eintrag wählen, „Löschen“ per `Invoke`, Rückfrage per Snapshot lesen, „Ja“ per `Invoke` –
  ohne Zeitüberschreitung (z. B. mit agent-desktop), mit einem Test-Tresor über `--vault`.
