# Passwortmanager (Bitwarden, Passbolt) – gemeinsame Festlegung (C# und Rust)

Zugangsdaten können ihr Kennwort (bei Bitwarden auch einen SSH-Schlüssel) aus einem Passwortmanager beziehen. Im
Tresor steht dann nur ein **Verweis** auf den Eintrag; geholt wird erst beim Verbinden. Zuordnung zu Verbindungen und
„Standard für RDP/SSH“ funktionieren wie bei allen Zugangsdaten. Beide Versionen halten sich an dieses Dokument;
Tresorformat und Zusammenführen bleiben wie in [SYNC.md](SYNC.md), Kommandozeile und UIA wie in [AUTOMATION.md](AUTOMATION.md).

Angebunden wird über die **offiziellen Kommandozeilenprogramme** der Hersteller – kein Nachbau ihrer Verschlüsselung:
- Bitwarden (auch Vaultwarden): Bitwarden CLI `bw` (`bw.exe`, npm `@bitwarden/cli` → `bw.cmd`).
- Passbolt: `go-passbolt-cli` (`passbolt.exe`).

## 1. Tresorformat

`Credential` bekommt zwei Elemente **am Ende** (nach `Modified`; in C# Eigenschaften am Ende der Klasse):

| Element | Inhalt |
|---|---|
| `Source` | leer = im Tresor (wie bisher) · `bitwarden` · `passbolt` |
| `SourceId` | Kennung des Eintrags (Bitwarden-Element-Id bzw. Passbolt-Ressourcen-Id); leer bei `Source` leer |

- Erlaubt für `SourceId`: 1–64 Zeichen aus `0-9 a-z A-Z -`, **nicht** mit `-` am Anfang (die Kennung steht als
  Argument auf der Befehlszeile und darf keine Option sein). Anderes wird nicht gespeichert (Fenster: Fehlermeldung,
  CLI: `usage`). Unbekannte `Source`-Werte (neuere Version) bleiben erhalten und gelten beim Verbinden als Fehler
  („Unbekannte Quelle“).
- Ist `Source` gesetzt, bleibt `Password` **leer** (beim Umstellen auf einen Passwortmanager wird es gelöscht).
  `UserName` und `Name` sind beim Verknüpfen übernommene Kopien des Eintrags (Anzeige, Rückfall) und dürfen geändert
  werden. `Domain`, `KeyFile`, `KeyPassphrase`, `PrivateKey`/`PublicKey` bleiben lokal und wirken wie bisher.
- `Credential.same_content` bzw. der Vergleich beim Zusammenführen und in „nur eigene Änderungen übernehmen“ bezieht
  `Source` und `SourceId` ein. `Version` bleibt 1.
- Ältere Versionen ignorieren die Elemente und **verlieren sie beim Speichern** (die Zugangsdaten werden dort zu
  lokalen ohne Kennwort). Deshalb alle Rechner, die denselben Tresor nutzen, gemeinsam aktualisieren.

## 2. Beim Verbinden

Aus dem Eintrag werden geholt und **nur für diesen Start** in die Zugangsdaten eingesetzt (nie gespeichert):
- `UserName` ← Benutzername des Eintrags, falls nicht leer (sonst bleibt der lokale),
- `Password` ← Kennwort des Eintrags,
- nur Bitwarden, Element-Typ SSH-Schlüssel (5): `PrivateKey`/`PublicKey` ← Schlüssel des Elements (vor lokalem Schlüssel/Schlüsseldatei).

Geholt wird im Hintergrund (eigener Thread), danach läuft der Start wie bisher (TERMSRV bzw. Askpass). Für die
Rückfrage „mstsc hat eine eigene Anmeldung“ gilt: Zugangsdaten mit `Source` übergeben ein Kennwort.
„Kennwort kopieren“ holt es ebenso und legt es wie bisher für 30 s in die Zwischenablage.

**Entsperren:** Ist der Passwortmanager in dieser Sitzung noch nicht entsperrt, fragt das Fenster vorher nach
(Dialog „… entsperren“, §5.3) und setzt danach die wartenden Starts fort. Sperren des Remote Managers (Strg+L, Beenden)
verwirft Sitzung bzw. Passphrase im Speicher; bei Bitwarden zusätzlich `bw lock` (im Hintergrund, Fehler egal).

## 3. Lokale Einstellungen je Tresor und Rechner

Wie Nextcloud/OneDrive (SYNC.md §4.1) im lokalen Ordner, `<TresorId>` wie dort:

```xml
<!-- bitwarden-<TresorId>.xml -->
<BitwardenConfig>
  <Program>C:\Tools\bw.exe</Program>      <!-- leer = automatisch suchen (§4.1) -->
  <Server>https://vault.bitwarden.eu</Server> <!-- leer = wie in bw eingestellt; wird nur beim Anmelden gesetzt -->
</BitwardenConfig>

<!-- passbolt-<TresorId>.xml -->
<PassboltConfig>
  <Program></Program>
  <Server>https://passbolt.firma.de</Server> <!-- Pflicht; https, Ausnahme http://localhost|127.0.0.1 -->
  <Mfa>none|ask|secret</Mfa>                 <!-- zweiter Faktor (TOTP): keiner | Code abfragen | Geheimnis hinterlegt -->
</PassboltConfig>
```
Fehlt eine Datei, gelten leere Werte bzw. `none`. Geheimnisse liegen nie in diesen Dateien, sondern im Systemspeicher
(Windows DPAPI CurrentUser in `<art>-<TresorId>.bin`, Entropie `RemoteManager|<Zweck>|<voller Tresorpfad klein>`;
Linux `secret-tool … application remote-manager <art> <TresorId>`):

| `<art>` | Zweck | Inhalt | wann |
|---|---|---|---|
| `bitwarden` | `Bitwarden` | Master-Passwort von Bitwarden | nur mit „auf diesem Rechner merken“ |
| `passbolt-key` | `PassboltKey` | privater OpenPGP-Schlüssel (ASCII-armored) | immer (Pflicht) |
| `passbolt` | `Passbolt` | Passphrase des Schlüssels | nur mit „merken“ |
| `passbolt-totp` | `PassboltTotp` | TOTP-Geheimnis (Base32) | nur bei `Mfa=secret` |

Ein importierter Schlüssel muss `-----BEGIN PGP PRIVATE KEY BLOCK-----` enthalten (sonst Fehlermeldung). Zeilenenden
werden zu `\n`.

## 4. Aufruf der Hersteller-Programme

### 4.1 Programm finden
`Program` gesetzt → genau diese Datei (fehlt sie: Fehler „nicht gefunden“). Sonst der Reihe nach: Ordner des eigenen
Programms (`bw.exe`/`passbolt.exe`, Linux `bw`/`passbolt`), dann `PATH` (Windows: `bw.exe`, `bw.cmd`, `passbolt.exe`;
Linux: `bw`, `passbolt`), dann nur Windows `%APPDATA%\npm\bw.cmd`.

### 4.2 Allgemein
- Kein Fenster (Windows `CREATE_NO_WINDOW`), stdout/stderr getrennt lesen (UTF-8), Zeitlimit **90 s**, danach den
  ganzen Prozessbaum beenden (Windows `taskkill /T /F /PID <pid>` – hinter `bw.cmd` läuft node als Kind von cmd.exe)
  → Fehler „Zeitüberschreitung“.
- Beim Suchen im `PATH` nur absolute Einträge (ein `.` würde ein im aktuellen Ordner abgelegtes Programm starten).
- **Geheimnisse nie auf der Befehlszeile** – nur über Umgebungsvariablen des Kindprozesses bzw. stdin. Aus der
  geerbten Umgebung werden entfernt: `RM_MASTER_PASSWORD`, `RM_BITWARDEN_PASSWORD`, `RM_PASSBOLT_PASSPHRASE`,
  `RM_PASSBOLT_TOTP`, `BW_SESSION`, `BW_PASSWORD`, `RM_BW_PASSWORD`, `USERPASSWORD`, `USERPRIVATEKEY`, `MFATOTPTOKEN`.
- stdin wird geschlossen (leer), außer beim TOTP-Code (§4.4).
- Argumente bestehen nur aus festen Wörtern und einer geprüften Kennung (§1) bzw. der Server-URL – nie aus Suchtext
  (gesucht wird im Remote Manager).

### 4.3 Bitwarden
Jeder Aufruf endet mit `--nointeraction --response`; zusätzlich `BW_NOINTERACTION=true` in der Umgebung, ab dem
Entsperren `BW_SESSION=<Sitzungsschlüssel>`. Innerhalb eines Programms laufen bw-Aufrufe **nacheinander** (eine Sperre),
weil bw seinen Zustand in eine Datei (`data.json`) schreibt.

| Zweck | Aufruf | Ergebnis |
|---|---|---|
| Status | `bw status` | `data.template` (oder `data`): `status` = `unauthenticated`/`locked`/`unlocked`, `userEmail`, `serverUrl` |
| Entsperren | `bw unlock --passwordenv RM_BW_PASSWORD` mit `RM_BW_PASSWORD=<Master-Passwort>` | `data.raw` = Sitzungsschlüssel |
| Abgleichen | `bw sync` (nach dem Entsperren; Fehler nur als Hinweis) | – |
| Liste | `bw list items` | `data.data[]` (oder `data[]`) |
| Eintrag | `bw get item <SourceId>` | `data` |
| Sperren | `bw lock` | – |
| Server setzen | `bw config server <url>` (nur vor dem Anmelden, nur wenn abweichend) | – |

Antwort: stdout ist JSON `{"success":true,"data":…}` bzw. `{"success":false,"message":"…"}`; Exit-Code ≠ 0 bei Fehler.
Ist stdout kein JSON, gilt bei Exit 0 der ganze Text als `data` (beim Entsperren: der Sitzungsschlüssel), sonst stderr
als Fehlermeldung.
Element: `id`, `name`, `type` (1 Anmeldung, 5 SSH-Schlüssel; andere werden in der Liste ausgelassen), `deletedDate`
(gesetzt → auslassen), `login.username`, `login.password`, `login.uris[0].uri`, `sshKey.privateKey`, `sshKey.publicKey`.

**Anmelden** (einmalig je Rechner, mit zweitem Faktor/Geräteprüfung) ist interaktiv und läuft in einem eigenen
Konsolenfenster, in das der Benutzer tippt: Windows `cmd.exe /d /v:off /k ""<Programm>" login"`, Linux wie das SSH-Terminal
(`konsole --hold -e <Programm> login` bzw. `x-terminal-emulator -e …`). Ist `Server` gesetzt und `bw status` meldet
`unauthenticated` mit anderem `serverUrl`, wird vorher `bw config server <Server>` ausgeführt. Ein Programmpfad mit
`" % ^ & | < > !` wird dafür abgelehnt.

### 4.4 Passbolt
Konfiguration nur über die Umgebung des Kindprozesses (go-passbolt-cli liest sie ohne Präfix):
`SERVERADDRESS=<Server>`, `USERPRIVATEKEY=<Schlüssel>`, `USERPASSWORD=<Passphrase>`, `MFAMODE` =
`none` (Mfa=none) · `interactive-totp` (Mfa=ask; der Code steht dann als eine Zeile mit `\n` auf stdin, danach wird
stdin geschlossen) · `noninteractive-totp` mit `MFATOTPTOKEN=<Geheimnis>` (Mfa=secret).

| Zweck | Aufruf | Ergebnis |
|---|---|---|
| Liste / Entsperren prüfen | `passbolt list resource --column id --column name --column username --column uri -j` | JSON-Array |
| Eintrag | `passbolt get resource --id <SourceId> -j` | JSON-Objekt `name`, `username`, `uri`, `password` |

stdout kann vor dem JSON Leerzeilen enthalten → ab dem ersten `[` bzw. `{` lesen; Schlüssel ohne Rücksicht auf
Groß-/Kleinschreibung. Fehler: Exit-Code ≠ 0, Meldung auf stderr mit Vorsatz `Error: `.
„Entsperren“ prüft bei Passbolt nur die Einstellungen (§4.5 „nicht eingerichtet“) und legt die Passphrase in den
Speicher; geprüft wird sie vom ersten echten Aufruf (Liste bzw. Eintrag holen). Scheitert der mit einem Anmeldefehler,
wird sie verworfen und der Dialog fragt erneut. Jeder Aufruf meldet sich neu an – bei `Mfa=ask` braucht deshalb jeder
Aufruf einen frischen Code (nie einen Code für einen bloßen Prüfaufruf verbrauchen).

### 4.5 Fehler (gleiche deutsche Meldungen in beiden Versionen, Vorsatz „Bitwarden: “ bzw. „Passbolt: “)
| Fall | erkannt an | Meldung | Folge |
|---|---|---|---|
| Programm fehlt | §4.1 | „Programm nicht gefunden – bitte die Bitwarden CLI (bw) installieren oder den Pfad unter ‚Passwortmanager‘ angeben.“ (Passbolt: „… go-passbolt-cli (passbolt) …“) | – |
| nicht eingerichtet | Passbolt: Server nicht https (§3), kein Schlüssel, bei Mfa=secret kein Geheimnis | „noch nicht eingerichtet – bitte unter ‚Passwortmanager‘ die Server-Adresse (https://…) angeben.“ bzw. „… den privaten Schlüssel importieren.“ bzw. „… das TOTP-Geheimnis hinterlegen.“ | – |
| nicht angemeldet | `not logged in` / Status `unauthenticated` | „nicht angemeldet – bitte unter ‚Passwortmanager‘ einmalig ‚Anmelden …‘.“ | – |
| gesperrt | `Vault is locked` / `session key is invalid` | „Sitzung abgelaufen – bitte erneut entsperren.“ | Sitzung verwerfen |
| falsches Passwort | Bitwarden: `bw unlock` schlägt fehl. Passbolt: `authentication failed`, `passphrase` oder `unable to unlock` irgendwo, bzw. ein Anmeldefehler (`logging in…`) mit `password`, `passphrase`, `private key`, `decrypt`, `unlock` oder `401` – **nicht** Fehler beim Entschlüsseln eines einzelnen Eintrags („Decrypting Secret Data“) und nicht Netzfehler | „Entsperren fehlgeschlagen: <erste Zeile der Meldung>“ | Dialog bleibt offen, Passphrase/Sitzung verworfen |
| Code nötig/falsch | Passbolt: Anmeldefehler (Meldung beginnt mit `logging in` oder enthält `authentication failed`) mit `MFA`/`TOTP` | Mfa=ask: „Bestätigungscode (TOTP) nötig oder falsch.“ – Dialog fragt Code, **Passphrase bleibt** (MFA kommt erst nach der Schlüssel-Anmeldung). Mfa=none: „noch nicht eingerichtet – der Server verlangt einen Bestätigungscode – bitte unter ‚Passwortmanager‘ den zweiten Faktor einstellen.“ Mfa=secret: „Der erzeugte Bestätigungscode wurde abgelehnt – bitte das TOTP-Geheimnis und die Uhrzeit dieses Rechners prüfen.“ | – |
| nicht gefunden | `not found` / `does not exist` / `404` (ohne Rücksicht auf Groß-/Kleinschreibung) | „Eintrag nicht gefunden (gelöscht oder kein Zugriff mehr).“ | – |
| Zeit | §4.2 | „Zeitüberschreitung.“ | – |
| sonst | | erste Zeile von `message` bzw. stderr ohne `Error: `, höchstens 300 Zeichen | – |

## 5. Oberfläche

### 5.1 Dialog „Passwortmanager“ (`dlgPasswordManagers`, Menü „Mehr → Passwortmanager …“)
Reiter **Bitwarden**: `txtBwProgram` + `btnBwBrowse`, Hinweis mit gefundenem Programm; `txtBwServer`;
Status `lblBwStatus` (z. B. „Angemeldet als a@b.de · gesperrt“) mit `btnBwStatus` „Status prüfen“;
`btnBwLogin` „Anmelden …“ (§4.3); `chkBwRemember` „Master-Passwort auf diesem Rechner merken“.
Reiter **Passbolt**: `txtPbProgram` + `btnPbBrowse`; `txtPbServer`; Schlüssel `lblPbKey` („hinterlegt“/„fehlt“) mit
`btnPbKeyImport` „Schlüssel importieren …“ (Datei, z. B. Wiederherstellungs-Kit) und `btnPbKeyRemove`; `cmbPbMfa`
(„Kein zweiter Faktor“, „Code bei jedem Zugriff abfragen“, „TOTP-Geheimnis hinterlegen“) mit `txtPbTotp`;
`chkPbRemember` „Passphrase auf diesem Rechner merken“; `btnPbTest` „Verbindung testen“ (entsperrt, Ergebnis
„N Einträge“ in `lblPbStatus`).
Fuß: `btnPmCancel` „Abbrechen“, `btnPmSave` „Speichern“. Ausschalten von „merken“ löscht das gemerkte Geheimnis sofort
beim Speichern; eingeschaltet wird es beim nächsten erfolgreichen Entsperren gespeichert.

### 5.2 Zugangsdaten
Neue Zeile **Quelle** mit `optCredLocal` „Im Tresor“, `optCredBitwarden` „Bitwarden“, `optCredPassbolt` „Passbolt“.
Bei Bitwarden/Passbolt: Zeile **Eintrag** mit `lblCredSource` („„Name“ · Benutzer · Kennung 1a2b3c4d…“ bzw. „noch keiner
gewählt“) und `btnCredPick` „Eintrag wählen …“; statt des Kennwortfelds der Hinweis „Das Kennwort kommt beim Verbinden
aus Bitwarden.“ In der Liste steht unter dem Namen „Bitwarden · Benutzer“ bzw. „Passbolt · Benutzer“.
Übernehmen mit Quelle, aber ohne gewählten Eintrag → Fehlermeldung, nichts wird übernommen.
Beim Wählen eines Eintrags werden `SourceId`, `Name` (nur wenn leer oder noch „Neue Anmeldung“) und `UserName` übernommen.

### 5.3 Entsperren (`dlgPmUnlock`)
Je Passwortmanager läuft höchstens **ein** Entsperren gleichzeitig; was währenddessen gebraucht wird, wartet und läuft
danach mit der neuen Sitzung (ein zweites `bw unlock` machte die Sitzung des ersten ungültig). Ändern sich die
Einstellungen eines Passwortmanagers, legt ein vorher gestarteter Auftrag seinen Zugang nicht mehr ab (eine dabei neu
geöffnete Bitwarden-Sitzung wird mit `bw lock` beendet). Auch das erzwungene Sperren (Master-Passwort anderswo
geändert) verwirft die Sitzungen.

Titel „Bitwarden entsperren“ bzw. „Passbolt entsperren“, Text mit dem Anlass (`lblPmReason`, z. B. „Zum Verbinden mit
„DC01“ wird das Kennwort aus Passbolt geholt.“); `txtPmPassword` (Master-Passwort bzw.
Passphrase; fehlt, wenn sie schon im Speicher ist), `txtPmCode` (nur Passbolt mit Mfa=ask), `chkPmRemember`, Fehlerzeile
`lblPmError`, `btnCancel` „Abbrechen“, `btnOk` „Entsperren“. Während des Aufrufs ist `btnOk` gesperrt („Bitte warten …“).

### 5.4 Eintrag wählen (`dlgPmPicker`)
Die Auswahl gehört zu den Zugangsdaten, bei denen „Eintrag wählen“ gedrückt wurde (über deren Id – nicht zur gerade
markierten Zeile); sind die Zugangsdaten inzwischen geschlossen, öffnet sie sich nicht. `txtPmSearch` (filtert Name, Benutzer, Adresse; ohne Rücksicht auf Groß-/Kleinschreibung), Liste mit Einträgen
`pmItem:<Id>` (Name; darunter Benutzer · Adresse; SSH-Schlüssel mit Zusatz „SSH-Schlüssel“), `btnPmRefresh`
„Aktualisieren“ (Bitwarden: vorher `bw sync`), `btnCancel`, `btnOk` „Übernehmen“. Kennwörter aus der Liste werden
sofort verworfen, nie angezeigt.

## 6. Kommandozeile (Ergänzung zu AUTOMATION.md §2)

- Zugangsdaten-Objekt: nach `keyFingerprint` zusätzlich `"source":"local|bitwarden|passbolt"` und
  `"sourceId":"…|null"`. `hasPassword` meint nur ein im Tresor gespeichertes Kennwort.
- `add credential --label <l> [--user <u>] [--domain <d>] [--key-file <pfad>] [--password-stdin | --bitwarden <id> | --passbolt <id>]`
  – `--user` ist nur ohne `--bitwarden`/`--passbolt` Pflicht. Höchstens eine der drei Optionen, sonst `usage`; ungültige
  Kennung → `usage`. Die CLI prüft den Eintrag nicht (kein Zugriff auf den Passwortmanager).
- `set credential <bezeichnung|id> [--label <l>] [--user <u>] [--domain <d>] [--key-file <pfad>] [--password-stdin | --bitwarden <id> | --passbolt <id> | --local]`
  – nur angegebene Felder; ohne Feldangabe `usage`. `--bitwarden`/`--passbolt` löschen ein gespeichertes Kennwort;
  `--local` stellt auf „im Tresor“ zurück (Kennwort leer, außer mit `--password-stdin`, das dann `--local` einschließt).
  Antwort `credential`, `backup`.
- `list bitwarden` / `list passbolt` – Antwort `"entries":[{"id","name","user","uri","type":"login|ssh-key"}]` (nie
  Kennwörter), sortiert nach Name (ohne Rücksicht auf Groß-/Kleinschreibung, dann Benutzer). Bei Bitwarden-SSH-Schlüsseln
  ist `user` leer und `uri` der Fingerabdruck (`sshKey.keyFingerprint`). Reihenfolge der Prüfungen nach dem Entsperren
  des Tresors: Programm finden (fehlt → `error`), dann Passwort bzw. Passphrase: gemerktes Geheimnis, sonst
  `RM_BITWARDEN_PASSWORD` bzw. `RM_PASSBOLT_PASSPHRASE` (bei Mfa=ask zusätzlich der Code aus `RM_PASSBOLT_TOTP`); fehlt
  es → `locked` (3), Meldung „Bitwarden: kein gemerktes Master-Passwort auf diesem Rechner und RM_BITWARDEN_PASSWORD ist
  nicht gesetzt.“ bzw. „Passbolt: kein gemerktes Passphrase auf diesem Rechner und RM_PASSBOLT_PASSPHRASE ist nicht
  gesetzt.“; dann Entsperren und Liste: Fehler mit „neu eingeben“ (gesperrt, Entsperren fehlgeschlagen, Code) → `locked`,
  alle anderen (nicht angemeldet, nicht eingerichtet, nicht gefunden, Zeit, sonst) → `error` (1), Meldung nach §4.5.
  Nach `list bitwarden` folgt `bw lock` (auch nach einem Fehler der Liste).

## 7. Tests
- Nachbauten `tools/mock_bw.py` und `tools/mock_passbolt.py` (Zustand in einer JSON-Datei aus `MOCK_BW_STATE` bzw.
  `MOCK_PB_STATE`). Sie **schlagen fehl**, wenn ein Geheimnis in den Argumenten steht, `--nointeraction`/`--response`
  fehlen (bw) oder stdin bei Mfa≠ask nicht leer ist. Aufruf über eine `.cmd`- bzw. Shell-Hülle als `Program`.
- Geprüft: Entsperren (richtig/falsch), Liste, Eintrag holen (Anmeldung, SSH-Schlüssel), gesperrt/abgelaufen, nicht
  gefunden, nicht angemeldet, Passbolt mit `none`/`ask`/`secret`, Zeitüberschreitung, Umgebung ohne fremde Geheimnisse.
- Tresor: `Source`/`SourceId` bleiben in beiden Richtungen C#⇄Rust erhalten; Zusammenführen berücksichtigt sie.
- CLI-Kreuztest: `add`/`set credential --bitwarden …` der einen Version, `list credentials` der anderen → gleich.
