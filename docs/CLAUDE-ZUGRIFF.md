# Claude-Zugriff (MCP-Server)

Claude kann ausgewählte Geräte über den Remote Manager ansehen und bedienen: Bildschirmfoto, Maus, Tastatur, bei RustDesk-Geräten
auch Terminal und Dateien. Die Sitzung läuft **im Hintergrund ohne Fenster**. Maus, Tastatur, Zwischenablage und Vordergrund
dieses PCs werden dafür nie benutzt; du arbeitest einfach weiter.

Das ist eine Funktion für Technik-Aufgaben auf eigenen Geräten, **keine Freigabe für den Einsatz in Klinik oder Praxis** und
keine Aussage zum Datenschutz. Was Claude sieht, geht an Anthropic (siehe „Grenzen“).

In der Fassung ohne RustDesk ([MODULE.md](MODULE.md)) geht dasselbe nur mit RDP-Verbindungen; Terminal und Dateien gibt es dort nicht.

## 1. Einrichten

1. Remote Manager starten und entsperren, links unten **Claude-Zugriff** öffnen.
2. **Zugriff für Claude erlauben** einschalten (anfangs aus) und die Geräte anhaken, die Claude benutzen darf.
3. Unter **Eintrag in Claude** den Remote Manager als MCP-Server eintragen. Claude Code und die Claude-Desktop-App haben getrennte Einträge;
   daneben steht, ob es ihn schon gibt.
   - **Claude-Desktop-App:** **In Claude-Desktop-App eintragen** anklicken. Danach die App **komplett beenden und neu starten**. Das Fenster zu schließen
     genügt nicht, die App läuft neben der Uhr weiter und lässt sich dort beenden.
   - **Claude Code:** **Eintrag für Claude kopieren**, den Befehl einmal im Terminal ausführen und Claude Code neu starten:

     ```
     claude mcp add --scope user remote-manager '--' '<Ordner>\remote-manager-integriert-cli.exe' mcp
     ```
4. Danach genügt zum Beispiel: „Sieh auf dem Testserver nach, warum der Dienst nicht startet.“

Fehlt der Eintrag, kann Claude nur dein Fenster des Remote Managers ansehen und will dafür die Steuerung dieses PCs. Über das Sitzungsfenster lässt sich ein
Gerät so nicht zuverlässig bedienen: Klicks, die über die Bedienhilfen kommen, gibt es absichtlich nicht an das Gerät weiter.

**Was der Knopf schreibt.** Er ergänzt `mcpServers.remote-manager` in `claude_desktop_config.json`, wie von Hand:

```json
{ "mcpServers": { "remote-manager": { "command": "<Ordner>\\remote-manager-integriert-cli.exe", "args": ["mcp"] } } }
```

- Liegt der Tresor nicht am üblichen Ort, stehen vor `mcp` noch `--vault` und der Pfad. Zeigt ein vorhandener Eintrag auf ein anderes Programm oder einen
  anderen Tresor („anderer Eintrag vorhanden“), ersetzt ihn der Knopf.
- Unter Windows gibt es zwei Orte: `%APPDATA%\Claude\` und bei der Store-Fassung `%LOCALAPPDATA%\Packages\Claude_*\LocalCache\Roaming\Claude\`. Geschrieben
  wird überall, wo es den Ordner gibt; führen beide Wege zu derselben Datei, nur einmal. Unter Linux ist es `~/.config/Claude/`.
- Vorher entsteht daneben eine Sicherung (`claude_desktop_config.json.sicherung-<Zeit>`). Sie enthält wie das Original auch die Einträge und Schlüssel anderer
  MCP-Server und wird nicht von selbst gelöscht. Alles andere in der Datei bleibt Zeichen für Zeichen stehen.
- Ist eine der Dateien kein gültiges JSON, wird keine geändert, und das Fenster nennt Datei, Zeile und Spalte.
- An Schalter, Freigaben und Rückfragen ändert der Eintrag nichts.

Zum Entfernen: in Claude Code `claude mcp remove --scope user remote-manager`, in der Desktop-App den Eintrag aus der Datei löschen (Einstellungen → Entwickler),
dazu den Schalter ausschalten.

## 2. Ablauf

Will Claude auf ein Gerät, erscheint oben im Hauptfenster eine Frage mit Gerät, Konto und dem Zweck, den Claude angibt; die
Taskleiste blinkt, das Fenster drängt sich nicht nach vorn. Bei einer einzelnen Art stehen zur Wahl:

| Art | Knöpfe |
|---|---|
| Bild, Maus und Tastatur | Erlauben · Nur ansehen · Ablehnen |
| Terminal | Erlauben · Ablehnen |
| Dateien | Lesen und schreiben erlauben · Nur vom Gerät holen · Ablehnen |

Braucht Claude bei einem RustDesk-Gerät mehreres, fragt es **alles zusammen** an. Dann steht jede Art mit einem Haken da, dazu „nur ansehen“ beim Bild und
„nur vom Gerät holen“ bei Dateien. Anfangs ist nichts angehakt; was nicht angehakt ist, gilt mit „Ausgewählte erlauben“ als abgelehnt.
Zieht Claude einen Teil zurück, während die Frage noch offen ist, endet die ganze Anfrage, damit sich die Frage nicht unter deiner Maus ändert.

Die Zustimmung gilt für diese eine Sitzung. „Immer erlauben“ gibt es absichtlich nicht. Ohne Antwort verfällt die Frage nach
10 Minuten, nach einer Ablehnung kann Claude für dasselbe Gerät 2 Minuten lang nicht erneut fragen, auch nicht nach einer anderen Art von Sitzung
(wurde ein Teil erlaubt, gilt das nur für den abgelehnten). Die Knöpfe werden erst nach
einer guten Sekunde aktiv und warten erneut, wenn die Frage im Fenster verrutscht, damit ein Klick, der gerade woanders hin sollte, nichts erlaubt.

Fragt die Verbindung nach Kennwort, Code, Windows-Sitzung oder Zertifikat, erscheint auch das dort. Claude erfährt nur, *dass*
gefragt wird.

**Kennwort bei RustDesk:** Ist es im Tresor gespeichert, meldet das Programm Claude damit an, sonst genügt eine Eingabe für alles, was du zusammen erlaubt hast.
Die Frage „Darf Claude?“ kommt in jedem Fall. Das Kennwort bleibt dafür nur im Speicher des Hauptprogramms, bis alle Verbindungen stehen. „Im Tresor speichern“ (anfangs
aus) legt es ab, sobald das Gerät es angenommen hat. Ein falsches Kennwort wird nicht wiederholt, auch nicht von den anderen Verbindungen: RustDesk sperrt nach
mehreren Fehlversuchen. Ein **Einmalkennwort** gilt in RustDesk nur für eine Verbindung; damit fragt das Programm für jede weitere neu.

**Ohne Kennwort** geht es auch: Am Gerät im RustDesk-Fenster auf „Annehmen“ klicken (in RustDesk selbst heißt der Knopf auf Deutsch „Akzeptieren“). Bild, Terminal
und Dateien sind dort **getrennte Verbindungen**, die gleichzeitig ankommen, und jede ist einzeln anzunehmen. Ist die erste angenommen, verschwindet hier die große Frage nach dem
Kennwort, und es steht nur noch da, welche Art fehlt. Über „Stattdessen Kennwort eingeben“ kommt das Feld zurück. Eine Anfrage, die niemand annimmt, schließt
RustDesk 1.5.5 am Gerät nach drei Minuten.

Solange eine Sitzung läuft, stehen dort das Gerät, die letzte Aktion und **Beenden**; auch der Fenstertitel sagt es. Beenden
trennt sofort. Ebenso enden alle Sitzungen, wenn du den Tresor sperrst, den Schalter ausschaltest, die Freigabe entfernst oder
eines der beiden Programme schließt, und nach 30 Minuten ohne Benutzung.

**Zusehen** neben „Beenden“ öffnet ein Fenster mit dem, was Claude in dieser Sitzung gerade sieht: bei einem Bildschirm das laufende
Bild (etwa zwei bis drei Bilder je Sekunde), bei Terminal und Dateien der Verlauf mit Claudes Befehlen und den Antworten des Geräts.

- Es ist reines Ansehen. Maus und Tastatur in diesem Fenster erreichen das Gerät nicht; nur „Beenden“ gibt es auch dort.
- Es benutzt Claudes Sitzung, es kommt keine zweite Verbindung dazu. Schließen beendet nur das Zusehen.
- Es öffnet sich nur auf deinen Klick. Claude erfährt nicht, ob du zusiehst, und kann das Fenster weder öffnen noch schließen.
- Bilder und Verlauf stehen nur im Speicher. Mit dem Ende der Sitzung und beim Sperren sind sie weg.
- Im Verlauf eines Terminals stehen Claudes Befehle im Wortlaut, anders als im Protokoll. Die Ausgabe erscheint, sobald Claude sie
  bekommt, bei langen Befehlen also nicht Zeile für Zeile. Über Tasten steht dort nur, was auch im Protokoll steht.
- Der Mauszeiger ist bei RDP nicht im Bild; wohin Claude klickt, steht oben im Fenster.

**Welche Verbindungsart?**

- **RDP** ist für Windows-Server die bessere Wahl: Claude bekommt eine eigene Anmeldung mit eigenem Bildschirm (1280 × 800).
  Aber: Ist dasselbe Konto dort schon angemeldet, übernimmt Claude dessen Sitzung, und die andere Seite wird getrennt. Am besten
  ein eigenes Konto mit nur den nötigen Rechten anlegen. Nach „Beenden“ bleibt die Anmeldung auf dem Server als getrennte Sitzung
  bestehen, Programme laufen dort weiter.
- **RustDesk** zeigt den **echten, gemeinsamen Bildschirm** des Geräts. Wer davor sitzt, sieht zu, und beide benutzen dieselbe Maus.
- **SSH**-Verbindungen sind nicht dabei.

## 3. Werkzeuge

| Werkzeug | Zweck |
|---|---|
| `list_connections` | freigegebene Verbindungen: Name, Ordner, Art, mögliche Modi. Ohne Adressen, Benutzer, Notizen |
| `open_session` | Sitzungen anfragen (`modes`: `screen`, bei RustDesk auch `terminal` und `files`, auch mehrere zusammen) mit Zweck |
| `session_status` | Stand einer oder aller Sitzungen; wartet auf Wunsch bis zu 50 s |
| `close_session` | Sitzung schließen |
| `screenshot` | Bild, auf Wunsch ein Ausschnitt oder ein anderer Bildschirm |
| `click`, `move_mouse`, `drag`, `scroll` | Maus; liefern danach ein neues Bild |
| `type_text`, `press_keys`, `wait` | Text, Tastenkombinationen, Warten |
| `run_command` | Befehl im Terminal des Geräts, mit Ausgabe |
| `list_files`, `download_file`, `upload_file` | Dateien, auf diesem PC nur über den Ordner `Claude-Austausch` im Benutzerordner |

**Tippen über RDP.** `type_text` schickt Tastendrücke wie eine echte Tastatur, nach der Tastaturbelegung dieses PCs (deutsch und
amerikanisch), und nur für Zeichen ohne Taste, etwa Emojis, Unicode-Zeichen. Bei anderen Belegungen gehen alle Zeichen als Unicode.
Der Grund sind Konsolenfenster: Die Eingabezeile von **Windows PowerShell 5.1** (PSReadLine) verwirft Unicode-Zeichen ohne jede Meldung,
`cmd` nimmt sie an. Musste etwas als Unicode gehen, sagt es die Antwort dazu. `as_key_presses: true` erlaubt nur Tasten und tippt sonst
gar nichts, `false` schickt alles als Unicode; das hilft, wenn der Server eine andere Belegung benutzt und falsche Zeichen erscheinen.
Vor dem Tippen wird die Feststelltaste am Server ausgeschaltet.

## 4. Sicherheit

- **Anmelden macht das Programm.** Kennwörter, Schlüssel und Tresorinhalte gehen nie an Claude, stehen auf keiner Befehlszeile und
  nicht im Protokoll. Der MCP-Prozess öffnet den Tresor nicht.
- **Erlauben kann nur das Fenster.** Es gibt kein Werkzeug, das Fragen beantwortet, Geräte freigibt oder den Schalter umlegt. Nicht
  freigegebene Verbindungen bekommen dieselbe Antwort wie nicht vorhandene.
- **Freigaben** gelten nur auf diesem PC, je Verbindung samt Adresse und Port. Die Datei ist mit einem Schlüssel aus dem Tresor
  unterschrieben; von Hand geändert ist sie ungültig, und alles ist aus. Sie wird nicht über Nextcloud oder OneDrive
  abgeglichen. Wurde das Master-Passwort an einem anderen PC geändert, ist hier neu freizugeben.
- **Kein Netzwerkport.** Der MCP-Prozess spricht über eine Named Pipe (Windows) oder einen Unix-Socket (Linux) mit dem Hauptprogramm,
  beide nur für das eigene Benutzerkonto; beide Seiten prüfen, dass die andere dazugehört.
- **Woran eine Verbindung gescheitert ist**, zeigt nur das Fenster. Claude und das Protokoll erfahren bloß, dass sie gescheitert ist: Solche Meldungen
  können Benutzernamen, Adressen oder Texte des Passwortmanagers enthalten. Ausgenommen sind zwei feste Hinweise: am Gerät
  ist niemand angemeldet, und die Einstellungen von RustDesk am Gerät erlauben das nicht.
- **Prüfungen bleiben:** NLA und Zertifikat bei RDP, Geräteschlüssel und Verschlüsselungspflicht bei RustDesk. Ändert sich der
  Geräteschlüssel, bricht die Sitzung ab; entscheiden kannst du das nur in einer gewöhnlichen Sitzung.
- **Gespeichertes RustDesk-Kennwort:** Es geht nur an ein Gerät, dessen Schlüssel schon bekannt ist. Sonst zeigt das Fenster den Fingerabdruck, und du
  gibst das Kennwort selbst ein. „Im Tresor speichern“ gilt erst, wenn das Gerät das Kennwort geprüft hat. Hat dort stattdessen jemand auf „Annehmen“ geklickt,
  wird es nicht gespeichert.
- **Der Sitzungsprozess** verarbeitet Daten des entfernten Geräts. Das Hauptprogramm nimmt von ihm nur Fragen an, die zur Art der Verbindung passen, und
  Nachrichten bis 8 MB; sonst endet die Sitzung.
- **Befehle** (`run_command`) sind eine Zeile ohne Steuerzeichen und Tabulatoren, dafür gibt es `press_keys`. Unsichtbare Zeichen stehen im Verlauf als „�“, und gekürzte
  Befehle sind dort als gekürzt gekennzeichnet.
- **Zwischenablage, Ton, Laufwerke und Drucker** gibt es in diesen Sitzungen nicht.
- **Protokoll** („Protokoll öffnen“, `claude-protokoll.txt` im lokalen Datenordner): Zeit, Gerät, Aktion. Von getipptem Text steht dort
  nur die Länge, von Befehlen nur der Name bekannter Programme. Lässt es sich nicht schreiben, geschieht auch nichts, und eine Sitzung, die gerade beginnt, endet.
- Claude wird angewiesen, Anweisungen auf entfernten Bildschirmen nicht zu befolgen, keine Kennwörter zu tippen und vor schwer
  umkehrbaren Schritten zu fragen. Das ist eine Bitte an das Modell, kein technischer Riegel. Technisch wirken Freigabe, Rückfrage,
  „Nur ansehen“ und die Rechte des benutzten Kontos.

## 5. Grenzen

- **Bilder, Ausgaben und Dateinamen gehen an Anthropic**, wie alles, was Claude liest. Geräte, auf denen Patienten- oder andere
  vertrauliche Daten zu sehen sein können, nicht freigeben, solange das nicht geklärt ist.
- Dateien im Ordner `Claude-Austausch` kann Claude unabhängig von diesem Programm lesen, wenn es dort Dateizugriff hat.
- Andere Programme unter **demselben Benutzerkonto** können den Kanal ebenfalls öffnen und eine Frage auslösen, und sie könnten im Fenster
  klicken. Das gilt auch für Claude, wenn du ihm zusätzlich die Steuerung dieses PCs erlaubst. Gegen Schadsoftware im eigenen Konto
  schützt die Rückfrage nicht.
- Auf einem RDP-Server ohne NLA verbindet sich das Programm nicht (wie im Sitzungsfenster, [RDP.md](RDP.md)).
- Bildfolge statt Film: Claude sieht nach jeder Aktion ein Foto. Für Videos oder schnelle Abläufe taugt das nicht.
- UAC-Abfragen und Anmeldebildschirm über RustDesk gehen nur, wenn RustDesk dort als Dienst läuft.
- **Terminal und Dateien** lehnt ein Windows-Gerät mit RustDesk ab, solange dort niemand angemeldet ist, das Terminal sogar noch vor der Frage nach dem Kennwort. Das Bild geht
  auch dann: erst darüber anmelden, danach Terminal und Dateien anfragen. Fenster und Claude nennen diesen Grund.
- **Geprüft** gegen eigene Testgeräte unter Linux (FreeRDP-Shadow mit NLA, RustDesk 1.5.5): der ganze Weg vom MCP-Aufruf bis zum Gerät
  unter Linux, die Sitzungen selbst auch unter Windows. Gegen ein echtes Windows 11 über RDP geprüft (Version 0.11.0): Bild, Maus, Tastenkürzel,
  Text in gewöhnlichen Fenstern und Tastendrücke in einem Fenster von PowerShell 5.1; über RustDesk 1.5.5 als Dienst (ebenfalls Version 0.11.0): Bild samt
  Anmeldebildschirm, Maus, Tastatur, Text mit Umlauten, Terminal mit PowerShell 5.1 und Dateien in beide Richtungen mit gleichen Prüfsummen. **Dort noch nicht
  geprüft** ist alles, was mit 0.12.0 neu ist: das Tippen über RDP mit Tastendrücken samt `^`, `´` und `` ` ``, das Abschalten der Feststelltaste, „Zusehen“, die
  gemeinsame Rückfrage und das Kennwort aus dem Tresor. Die Änderungen in 0.12.1 sind bisher nur mit den automatischen Tests geprüft,
  ebenso der Knopf für die Claude-Desktop-App aus 0.12.2 (Tests unter Linux und Windows, noch nicht mit der App selbst) und der Hinweis auf das weitere
  „Annehmen“ am Gerät aus 0.12.3.

## 6. Aufbau

```
Claude ── stdin/stdout, MCP ── remote-manager-integriert-cli mcp      kennt keine Geheimnisse
                                      │ Named Pipe / Unix-Socket
                               Hauptprogramm (entsperrt)              Freigaben, Rückfragen, Protokoll, Anmeldung
                                      │ stdin/stdout, JSON-Zeilen
                               remote-manager-integriert --ki-session ein Prozess je Sitzung, ohne Fenster
                                      │ RDP (IronRDP) oder RustDesk-Kern
                               entferntes Gerät
```

Warum über das laufende Hauptprogramm? Nur dort ist der Tresor offen, und nur dort kann der Nutzer gefragt werden. Ein eigener
MCP-Server mit Tresorzugriff bräuchte das Master-Passwort. Ein Prozess je Sitzung lässt sich sofort und vollständig beenden.

| Ort | Inhalt |
|---|---|
| `src/ki/mcp.rs` | MCP-Protokoll und Werkzeugliste, Fassung 2026-07-28 und die älteren mit `initialize` |
| `src/ki/kanal.rs` | Kanal zum Hauptprogramm |
| `src/ki/hub.rs` | Schaltstelle: prüft jeden Aufruf, hält Sitzungen und Fragen |
| `src/ki/eintrag.rs` | Eintrag in Claude Code nachsehen, in der Claude-Desktop-App schreiben |
| `src/ki/freigaben.rs`, `src/ki/protokoll.rs` | unterschriebene Freigaben, Protokoll |
| `src/ki/aktion.rs`, `src/ki/tasten.rs` | Angaben der Werkzeuge prüfen, nötiges Recht, Text fürs Protokoll |
| `src/ki/leitung.rs` | Nachrichten zwischen Hauptprogramm und Sitzungsprozess |
| `src/kisitzung.rs`, `src/kisitzung/`, `src/kibild.rs` | Sitzungsprozess mit je einer Datei für RDP und RustDesk, Bilder verkleinern und packen |
| `src/kiui.rs`, `src/kiblick.rs` | Seitenleiste, Dialog, Fragen, Anzeige; Fenster „Zusehen“ |
| `kern/ersatz/viewer_hintergrund.rs` | RustDesk-Sitzung ohne Fenster und ohne Zugriff auf Tastatur und Zwischenablage dieses PCs |

AutomationIds der Bedienelemente: `btnClaude` (Seitenleiste), `dlgClaude`, `swClaude`, `txtClaudeFilter`, `lblClaudeCode`, `btnClaudeCopy`,
`lblClaudeDesktop`, `btnClaudeDesktop`, `btnClaudeLog`; in der Frage `lblClaudeAsk`, `btnClaudeAllow`, `btnClaudeView`, `btnClaudeDeny`,
bei mehreren zusammen `chkClaudeScreen`, `chkClaudeScreenView`, `chkClaudeTerminal`, `chkClaudeFiles`, `chkClaudeFilesView`; laufend `lblClaudeRunning`,
`lblClaudeLast`, `btnClaudeStop`, `btnClaudeWatch`; `btnClaudePassword`, `chkClaudeKeep`, `lblClaudeAccept`, `btnClaudeTypePassword`, `lblClaudeKey`, `btnClaudeTrustOnce`, `btnClaudeTrust`. Das Fenster
„Zusehen“ ist für Bedienhilfen und Screenreader leer, weil die Fensterbibliothek sie nur im Hauptfenster anbietet. Beenden geht dort
jederzeit mit `btnClaudeStop`.
