# Ordner, Nextcloud- und OneDrive-Abgleich

Format und Regeln stammen vom Remote Manager ohne RustDesk und gelten hier genauso; Tresor und Abgleichsdatei sind aber getrennt und
haben eine eigene Kennung ([RUSTDESK.md](RUSTDESK.md) §1). Wo unten „C#“ steht, ist dessen frühere Windows-Version gemeint.

## 1. Datenmodell-Erweiterungen (im verschlüsselten Tresorinhalt)

Neue Felder werden jeweils **am Ende** der bestehenden Klasse/Elementliste angehängt (ältere Programmstände ignorieren sie).

| Element | Neu | Format | Bedeutung |
|---|---|---|---|
| `Credential` | `<Modified>` | Zeitstempel UTC, siehe §1.1 | letzte inhaltliche Änderung dieser Anmeldung |
| `Connection` | `<Modified>` | Zeitstempel UTC | letzte inhaltliche Änderung (NICHT bei „Zuletzt verbunden“) |
| `RemoteManagerIntegriertData` | `<Folders><Folder>Pfad</Folder>…</Folders>` | Liste von Ordnerpfaden | ausdrücklich angelegte Ordner (auch leere) |
| `RemoteManagerIntegriertData` | `<Deleted><Tombstone Id="…" When="…" />…</Deleted>` | Liste | Löschmarken |
| `RemoteManagerIntegriertData` | `<SettingsModified>` | Zeitstempel UTC | letzte Änderung an Standard-Einstellungen, Standard-Zugangsdaten, CredentialCleanup, RdpLaunchMode |

Neue Angaben, die auch ältere Programmstände beim Speichern **behalten** müssen, gehören als `<Setting Key="…" Value="…" />` in die `Options` der Verbindung: Unbekannte
Elemente gehen dort verloren, unbekannte Schlüssel nicht (Beispiel: `rustdesk-password`, [RUSTDESK.md](RUSTDESK.md) §1).

Reihenfolge der Elemente in `RemoteManagerIntegriertData` danach: … `RdpLaunchMode`, `Folders`, `Deleted`, `SettingsModified`, `RustDeskServer`, `RustDeskToken`,
`RustDeskAllowHttp`, `RustDeskIdServer`, `RustDeskRelayServer`, `RustDeskKey`, `RustDeskAlwaysRelay`.
Reihenfolge in `Connection`: … `LastUsed`, `Modified`. In `Credential`: … `Notes`, `Modified`.

### 1.1 Zeitstempel
- Schreiben: UTC im Format `yyyy-MM-ddTHH:mm:ss.ffffffZ` (6 Nachkommastellen, `Z`). C#: `DateTime` mit `Kind=Utc`
  serialisiert XmlSerializer als `…Z` mit 7 Stellen – das ist ebenfalls erlaubt.
- Lesen: RFC 3339 / ISO 8601 mit `Z` oder Offset; fehlend, leer oder `0001-01-01T00:00:00` = „nie“ (kleiner als jeder echte Zeitpunkt).
- Vergleich immer als absoluter Zeitpunkt (UTC).

### 1.2 Löschmarken (`Tombstone`)
- `Id` = Id der gelöschten Verbindung bzw. Anmeldung; für Ordner `folder:<Pfad>`.
- `When` = Löschzeitpunkt (UTC, Format wie oben).
- Beim Löschen einer Verbindung/Anmeldung/eines Ordners wird eine Löschmarke angelegt bzw. aktualisiert.
- Beim Anlegen eines Ordners (auch als Ziel von Umbenennen/Verschieben) wird `folder+:<Pfad>` mit dem aktuellen Zeitpunkt
  angelegt bzw. aktualisiert (und die eigene `folder:<Pfad>`-Marke entfernt). Sonst würde ein gelöschter und später unter
  demselben Namen neu angelegter leerer Ordner beim Abgleich durch die alte Löschmarke der anderen Seite wieder verschwinden.
- Ordnermarken (`folder:`/`folder+:`) werden immer später gesetzt als alle Marken, die es zu diesem Pfad schon gibt
  (wie `Modified`, §1.3).
- Löschmarken älter als 180 Tage werden beim Speichern entfernt.

### 1.3 Wann `Modified` gesetzt wird
- Neu anlegen, bearbeiten (Dialog „Speichern“), duplizieren, importieren, Ordner verschieben/umbenennen (betroffene Verbindungen),
  Anmeldung im Zugangsdaten-Dialog geändert (nur tatsächlich geänderte Einträge; Vergleich aller Felder außer Modified).
- Verbinden (LastUsed) ändert `Modified` NICHT. Ausnahme: Kommt dabei der Schlüssel eines RustDesk-Geräts zum gespeicherten Kennwort dazu, ist es der alte Wert
  + 1 µs. So übernehmen ihn auch frühere Versionen, und jede Bearbeitung auf einem anderen PC geht trotzdem vor.
- Der neue Zeitstempel liegt immer **nach** dem bisherigen des Eintrags: jetzt, mindestens aber alter Wert + 1 µs. Sonst
  verliert eine Änderung gegen einen Stand von einem Rechner, dessen Uhr vorgeht. Gilt für alle Änderungen, auch
  Verschieben, Ordner umbenennen und `SettingsModified`.
- `SettingsModified` beim Übernehmen der Standard-Einstellungen, wenn sich etwas geändert hat.

## 2. Ordner (Gruppen mit Untergruppen)

- `Connection.Group` enthält den Ordnerpfad, Ebenen getrennt durch ` / ` (Leerzeichen-Schrägstrich-Leerzeichen),
  z. B. `Firma Muster / Domaincontroller`. Leer = oberste Ebene („Ohne Ordner“).
- Normalisieren beim Speichern: an `/` trennen, jede Ebene trimmen, leere Ebenen entfernen, mit ` / ` verbinden.
- Der Ordnerbaum = Vereinigung aus `Folders` und allen `Group`-Pfaden (inkl. aller Elternpfade).
- Ordner anlegen: Pfad zu `Folders` hinzufügen. Umbenennen/Verschieben: alle Pfade mit diesem Präfix (Ordner selbst und
  Unterordner, in `Folders` und `Group`) ersetzen; betroffene Verbindungen bekommen neues `Modified`; für den alten Pfad
  (und alte Unterordner) Löschmarken `folder:<alter Pfad>` anlegen. Löschen: nur leere Ordner (ohne Verbindungen in
  Ordner/Unterordnern); entfernt Pfad + Unterordner aus `Folders` und legt Löschmarken an.
- Anzeige: links Baum, rechts die Verbindungen des gewählten Ordners **einschließlich Unterordner**; Wurzel „Alle Verbindungen“.

## 3. Zusammenführen (Merge) lokal + entfernt

`merge(local, remote)`:
1. Löschmarken: Vereinigung, je `Id` die neueste `When`.
2. Verbindungen und Anmeldungen je `Id`:
   - nur auf einer Seite vorhanden: übernehmen, außer es existiert eine Löschmarke mit `When >= Modified` des Eintrags.
   - auf beiden Seiten: der Eintrag mit neuerem `Modified` gewinnt (Gleichstand: lokal). Bei Verbindungen danach
     `LastUsed = max(lokal, entfernt)`. Bei Gleichstand gilt für `CredentialId`: ist sie nur auf einer Seite `""`, gilt die
     der anderen (dort wurde der Verweis nur nach Regel 6 zurückgesetzt, ohne `Modified` zu ändern). Danach dieselbe Löschmarken-Prüfung wie oben.
   - Das gespeicherte RustDesk-Kennwort hat einen eigenen Zeitpunkt ([RUSTDESK.md](RUSTDESK.md) §1). Ist es bei gleicher ID auf der Seite, die nach `Modified`
     verliert, später geändert oder entfernt worden, gilt es von dort; bei gleichem Zeitpunkt wird nur ein fehlender Geräteschlüssel übernommen (bei zwei verschiedenen und
     gleichem `Modified` der alphabetisch letzte). In beiden Fällen
     ist `Modified` danach das spätere von beiden plus 1 µs: auf jedem PC derselbe Wert, und auch frühere Versionen übernehmen den Eintrag. Ohne diese Angabe (0.12.0)
     gilt sie als älter als jede andere.
   - Reihenfolge der Liste: lokale Reihenfolge, neue entfernte Einträge hinten anhängen.
3. Einstellungen (RdpDefaults, SshDefaults, DefaultRdpCredentialId, DefaultSshCredentialId, CredentialCleanup,
   RdpLaunchMode, RustDeskServer, RustDeskToken, RustDeskAllowHttp, RustDeskIdServer, RustDeskRelayServer, RustDeskKey, RustDeskAlwaysRelay, SettingsModified): komplett von der Seite mit neuerem `SettingsModified` (Gleichstand: lokal,
   für die beiden `Default*CredentialId` aber wie bei `CredentialId` in Regel 2).
4. `Folders`: Vereinigung beider Listen, ohne Pfade mit Löschmarke `folder:<Pfad>` – außer es gibt `folder+:<Pfad>` mit
   echt neuerem `When` (Ordner nach dem Löschen neu angelegt).
5. `Version` = Maximum.
6. Danach Verweise reparieren: `CredentialId`/`Default*CredentialId` auf nicht vorhandene Anmeldungen → Standard (`""`).

## 4. Nextcloud-Verbindung

### 4.1 Lokale Konfiguration (außerhalb des Tresors, wird vor dem Entsperren gebraucht)
Datei `nextcloud.xml` im lokalen Ordner (Windows `%LOCALAPPDATA%\RemoteManagerIntegriert`, Linux `~/.local/share/remote-manager-integriert`),
**je Tresor** (Dateiname `nextcloud-<TresorId>.xml`, TresorId wie beim Auto-Entsperren: SHA-256 des Tresorpfads in
Kleinbuchstaben, erste 8 Bytes als Hex in Großbuchstaben):

```xml
<NextcloudConfig>
  <Server>https://cloud.example.de</Server>      <!-- ohne Schrägstrich am Ende -->
  <User>loginName aus der Anmeldung</User>
  <RemotePath>RemoteManagerIntegriert/vault-integriert.rmv</RemotePath>
  <ETag>"…"</ETag>                                <!-- ETag des zuletzt abgeglichenen Stands, leer = nie -->
  <Pending>true|false</Pending>                    <!-- lokale Änderungen noch nicht hochgeladen -->
</NextcloudConfig>
```
Das App-Passwort liegt NICHT in dieser Datei: Windows DPAPI (CurrentUser) in `nextcloud-<TresorId>.bin`, Entropie
`RemoteManagerIntegriert|Nextcloud|<voller Tresorpfad klein>`; Linux `secret-tool store … application remote-manager-integriert nextcloud <TresorId>`.
Nur `https://` zulassen (Ausnahme `http://localhost`/`http://127.0.0.1` für Tests).

### 4.2 Anmeldung (Nextcloud Login Flow v2)
1. `POST {Server}/index.php/login/v2` (Header `User-Agent: RemoteManagerIntegriert`) → JSON `{"poll":{"token":"…","endpoint":"…"},"login":"…"}`.
2. `login`-URL im Browser öffnen (Linux: `xdg-open`; fehlt in einer KDE-Sitzung `KDE_SESSION_VERSION`, ergänzt sie das Programm). Der Dialog
   bietet die Adresse zusätzlich zum Kopieren an.
3. Alle 2 s `POST {endpoint}` mit Formular `token=<token>` (Content-Type `application/x-www-form-urlencoded`), bis HTTP 200 →
   JSON `{"server":"…","loginName":"…","appPassword":"…"}`; HTTP 404 = noch nicht angemeldet. Abbruch nach 10 Minuten
   oder durch den Benutzer.
4. `server` aus der Antwort als Server übernehmen.

### 4.3 WebDAV
- Datei-URL: `{Server}/remote.php/dav/files/{User}/{RemotePath}` (Pfadsegmente URL-kodiert), Basic-Auth `User:AppPasswort`.
- Lesen: `GET` → 200 (Inhalt + `ETag`) oder 404 (noch nicht vorhanden).
- Schreiben: `PUT` mit `If-Match: <ETag>` (bzw. `If-None-Match: *`, wenn die Datei noch nicht existiert) → 201/204 + neuer `ETag`
  (fehlt der Header in der Antwort: per `PROPFIND` Depth 0 `getetag` holen oder nächstes GET abwarten). 412 = jemand anderes
  hat inzwischen gespeichert → neu abgleichen (max. 3 Versuche).
- Ordner anlegen: `MKCOL` für jeden Elternordner von `RemotePath` (405 = existiert schon, ok).
- Systemproxy verwenden (Windows: Internet-Optionen/PAC inkl. Windows-Anmeldung am Proxy; Linux: `HTTPS_PROXY`).
  `NO_PROXY` gilt zusätzlich zu den festen Ausnahmen `127.0.0.1` und `localhost`.
- Zertifikate gegen den Zertifikatsspeicher des Systems prüfen (Firmen-Proxys mit eigener Stamm-CA).

### 4.4 Ablauf „Abgleichen“
Ob sich etwas geändert hat, entscheidet der **Inhalt**, nicht der ETag: Nextcloud 34 (getestet 03.11.2026) behält
den ETag teils bei, wenn kurz hintereinander (gleiche Sekunde) geschrieben wird – auch mit `X-OC-Mtime` nicht zuverlässig.
Dann erkennt ein ETag-Vergleich die Änderung nicht, und auch `If-Match` schützt nicht vor gleichzeitigem Überschreiben.
```
für bis zu 3 Versuche:
    remote = GET
    wenn 404: Elternordner anlegen → PUT (If-None-Match: *) der lokalen Datei → nachsehen (s. u.)
    sonst:
        entfernte Datei entschlüsseln:
            gleiche Salt+Runden wie lokal → mit vorhandenem Schlüssel
            Salt+Runden von vor einer eigenen Passwortänderung in dieser Sitzung → mit dem alten eigenen Schlüssel
            kein Schlüssel passt, aber remote.ETag == Konfig.ETag → unser früherer Stand (Passwort hier in einer früheren
                     Sitzung geändert bzw. Runden erhöht) → nicht zusammenführen, lokalen Stand hochladen (If-Match)
            sonst → Master-Passwort abfragen („wurde auf einem anderen Rechner geändert“); damit entschlüsseln und
                     danach Salt/Runden/Schlüssel der entfernten Datei übernehmen (lokales Passwort = entferntes)
        lokal == entfernt (inhaltlich, gleicher Schlüssel) → nichts zu tun, ETag merken, Pending=false, fertig
        merged = merge(lokal, entfernt); weicht merged von lokal ab → lokal speichern
        merged == entfernt (und nicht mit altem eigenem Schlüssel geöffnet) → NICHT hochladen, ETag merken, fertig
        sonst PUT (If-Match: remote.ETag) → nachsehen
    412 → nächster Versuch
    nachsehen: kurz warten (1 s), GET; enthält die Datei byte-genau das Hochgeladene → ETag (aus diesem GET) merken,
               Pending=false (nur wenn seitdem nicht lokal gespeichert wurde), fertig; sonst hat jemand gleichzeitig
               geschrieben → nächster Versuch (unsere Änderungen sind lokal vorhanden und werden erneut zusammengeführt)
nach 3 Versuchen: Fehler „mehrfach gleichzeitig geändert“, nächster Anlass gleicht erneut ab
```
Ergänzungen:
- „Inhaltlich gleich“ = Listen nach Id/Schlüssel sortiert verglichen, Zeitstempel als Zeitpunkt (nicht als Text: beide
  Versionen schreiben denselben Zeitpunkt verschieden) und Zeilenenden vereinheitlicht. Entspricht das Merge-Ergebnis dem entfernten Stand,
  wird es nur lokal übernommen und NICHT hochgeladen – sonst laden zwei Rechner endlos gegenseitig hoch.
- Der gespeicherte ETag entscheidet nur noch den Sonderfall „kein Schlüssel passt“ (s. o.); alles andere fällt über den Inhalt. Da jede Abfrage die
  Datei ohnehin lädt, kostet das nur das Entschlüsseln (ohne PBKDF2, Schlüssel liegt im Speicher).
- Ist trotzdem einmal ein Stand überschrieben worden (gleichzeitiges Schreiben nach dem Nachsehen), heilt sich das beim
  nächsten Abgleich des betroffenen Rechners: seine Einträge/Löschmarken stehen lokal und werden wieder zusammengeführt.
- Beim Beenden (C#) mit offener Änderung: derselbe Ablauf, Zusammenführen ohne Rückfragen, höchstens 8 s.
- Tests: Simulator `tools/mock_nextcloud.py` mit `POST /_sticky` (ETag bleibt gleich) und `POST /_inject?path=…`
  (fremder Stand direkt nach dem nächsten PUT).
- Hat die entfernte Datei Salt+Runden von **vor einer eigenen Passwortänderung in dieser Sitzung**, wird sie mit dem
  eigenen alten Schlüssel geöffnet, nicht nachgefragt, das neue lokale Passwort bleibt und das Ergebnis wird immer
  hochgeladen (sonst würde die eigene Änderung rückgängig gemacht). Der alte Schlüssel liegt nur im Speicher bis zum Sperren.
- Übernimmt ein Rechner über ein Ziel ein neues Master-Passwort (Schlüssel der entfernten Datei), behält er den bisherigen
  Schlüssel bis zum Sperren als „eigenen alten“ – genau wie nach einer eigenen Passwortänderung. Liegt die Datei bei einem
  zweiten Ziel noch unter dem alten Schlüssel, wird sie damit ohne Nachfrage geöffnet und unter dem neuen hochgeladen.
- Das Ergebnis eines Abgleichs, der vor dem Sperren, Trennen oder Neuverbinden gestartet wurde, wird vollständig verworfen:
  weder Schlüssel und Daten noch ETag/Pending werden übernommen, und es wird nicht nach einem Passwort gefragt. (Ein ETag
  ohne den zugehörigen Stand ließe den nächsten Abgleich eine fremde Datei als „unseren früheren Stand“ überschreiben.)
- Liefert das Ziel keinen ETag, wird eine vorhandene Datei nicht überschrieben (Fehler statt bedingungslosem Schreiben).
- Wann: nach dem Entsperren, ca. 2 s nach jedem lokalen Speichern (Pending=true setzen), per Knopf „Jetzt abgleichen“,
  beim Aktivieren des Fensters wenn der letzte Abgleich > 2 min her ist.
- Fehler (offline, 401, 5xx) blockieren nie die Arbeit: lokale Kopie bleibt maßgeblich, Status zeigt den Fehler,
  nächster Versuch beim nächsten Anlass. 401 → Hinweis „Nextcloud-Anmeldung erneuern“.

### 4.5 Einrichten / Neuer Rechner
- „Nextcloud verbinden“ (Menü Mehr): Server eingeben → Login Flow → Pfad (Vorschlag `RemoteManagerIntegriert/vault-integriert.rmv`) →
  sofort abgleichen (entfernt vorhanden: zusammenführen; nicht vorhanden: hochladen).
  Vorher Master-Passwort bestätigen lassen; ist es kürzer als 12 Zeichen, deutlich empfehlen, es zu ändern
  (die Datei liegt dann auf einem fremden Server).
  Anmeldungen mit nur verknüpfter Schlüsseldatei anbieten, den Schlüssel in den Tresor zu übernehmen (§5).
- Sperrbildschirm ohne lokalen Tresor: zusätzlich „Aus Nextcloud laden“ → Server + Login Flow + Pfad → GET →
  Datei lokal speichern → normal entsperren.
- „Nextcloud trennen“: Konfiguration + App-Passwort lokal löschen (entfernte Datei bleibt).

## 5. Schlüsseldatei in den Tresor übernehmen
Zugangsdaten-Dialog: Knopf „In den Tresor übernehmen“, wenn `KeyFile` gesetzt und `PrivateKey` leer: Datei lesen
(Prüfungen wie beim Import: kein .ppk, enthält „PRIVATE KEY-----“), `PrivateKey` setzen (LF-Zeilenenden, abschließendes `\n`),
`PublicKey` aus `<Datei>.pub` falls vorhanden, `KeyFile` leeren, `Modified` setzen. Die Originaldatei bleibt unverändert liegen.

## 6. OneDrive

OneDrive ist ein zweites Abgleichsziel neben Nextcloud. Die Datei ist dieselbe verschlüsselte `.rmv`-Datei, der Ablauf
ist §4.4 (der **Inhalt** entscheidet, zusammenführen nach §3, nach dem Schreiben nachsehen). Nextcloud und OneDrive
können gleichzeitig verbunden sein; abgeglichen wird nacheinander, jedes Ziel hat eigenen Status, ETag und `Pending`.
Wo in §4.4 „Nextcloud“ steht, gilt für OneDrive dasselbe mit den Lese-/Schreibregeln aus §6.2 bzw. §6.3.

Es gibt zwei Wege. Beide zeigen bei gleichen Vorgaben auf **dieselbe Datei** (`RemoteManagerIntegriert/vault-integriert.rmv` unter der
OneDrive-Wurzel) – ein Rechner mit OneDrive-Client kann den Ordner-Weg nutzen, ein anderer (z. B. Linux) die
Direkt-Anmeldung.

### 6.1 Lokale Konfiguration
Datei `onedrive-<TresorId>.xml` im lokalen Ordner (wie §4.1):

```xml
<OneDriveConfig>
  <Mode>folder|graph</Mode>
  <File>C:\Users\…\OneDrive - Firma\RemoteManagerIntegriert\vault-integriert.rmv</File>  <!-- nur folder: voller Pfad der Abgleichsdatei -->
  <ClientId>00000000-0000-0000-0000-000000000000</ClientId>          <!-- nur graph: Anwendungs-ID der App-Registrierung -->
  <Tenant>common</Tenant>            <!-- nur graph: common | organizations | consumers | Domäne | Verzeichnis-ID -->
  <Account>Anzeigename</Account>     <!-- nur graph, nur zur Anzeige -->
  <RemotePath>RemoteManagerIntegriert/vault-integriert.rmv</RemotePath>                   <!-- nur graph: Pfad ab der OneDrive-Wurzel -->
  <ETag>…</ETag>
  <Pending>true|false</Pending>
</OneDriveConfig>
```
Nicht benutzte Elemente bleiben leer. Das Refresh-Token (nur graph) liegt NICHT in dieser Datei: Windows DPAPI
(CurrentUser) in `onedrive-<TresorId>.bin`, Entropie `RemoteManagerIntegriert|OneDrive|<voller Tresorpfad klein>`; Linux
`secret-tool store … application remote-manager-integriert onedrive <TresorId>`.

### 6.2 Ordner-Weg (`Mode=folder`)
Die Abgleichsdatei liegt in einem Ordner, den ein OneDrive-Client synchronisiert (Windows: der eingebaute; Linux: z. B.
`onedrive` von abraunegg oder ein rclone-Mount). Das Programm selbst spricht nicht mit Microsoft.
- Vorschlag für `File`: `<OneDrive-Ordner>\RemoteManagerIntegriert\vault-integriert.rmv`; OneDrive-Ordner aus den Umgebungsvariablen
  `OneDriveCommercial`, sonst `OneDrive`, sonst `OneDriveConsumer` (Windows) bzw. `~/OneDrive` (Linux).
- `File` darf nicht der lokale Tresor selbst sein (gleicher Pfad) – der Abgleich braucht zwei getrennte Dateien.
- ETag = SHA-256 des Dateiinhalts als Hex in Kleinbuchstaben.
- Lesen: Datei lesen → Inhalt + ETag; nicht vorhanden = „noch nicht vorhanden“.
- Schreiben mit `If-Match`: Datei erneut lesen, ETag vergleichen, weicht er ab → Konflikt (nächster Versuch).
  Ohne vorhandene Datei: existiert sie inzwischen doch → Konflikt. Geschrieben wird in `<File>.tmp` im selben Ordner und
  dann über die Zieldatei umbenannt (ersetzend); schlägt das Umbenennen fehl (Datei vom Client gesperrt), direkt
  überschreiben und die `.tmp`-Datei löschen.
- Ordner: Nur der Ordner der Datei selbst wird angelegt, und nur solange noch nie abgeglichen wurde (gespeicherter ETag
  leer). Fehlt mehr oder fehlt er später, ist OneDrive verschoben oder nicht eingehängt → Fehler statt eines neuen
  Ordners, den niemand überträgt.
- Nachsehen: ohne Wartezeit erneut lesen und byte-genau vergleichen.
- Konfliktkopien des OneDrive-Clients (`vault-integriert-RECHNERNAME.rmv`) werden nicht ausgewertet: der betroffene Rechner hat
  seine Änderungen lokal und führt sie beim nächsten Abgleich wieder zusammen (wie §4.4 „heilt sich“).

### 6.3 Direkt-Anmeldung (`Mode=graph`, Microsoft Graph)
Voraussetzung ist eine **App-Registrierung** in Microsoft Entra (einmalig, durch den Benutzer oder den Entra-Admin):
Plattform „Mobilgerät- und Desktopanwendungen“ mit Umleitungs-URI `http://localhost`, delegierte Graph-Berechtigungen
`Files.ReadWrite` und `offline_access`, kein Geheimnis (öffentlicher Client). Ihre Anwendungs-ID ist `ClientId`.
`Tenant` ist bei einer Registrierung nur für die eigene Organisation deren Domäne oder Verzeichnis-ID, sonst `common`.

Adressen: `{Login} = https://login.microsoftonline.com`, `{Graph} = https://graph.microsoft.com/v1.0`. Nur für Tests
dürfen die Umgebungsvariablen `RM_ONEDRIVE_LOGIN` und `RM_ONEDRIVE_GRAPH` sie ersetzen – ausschließlich durch Adressen,
die mit `http://127.0.0.1` oder `http://localhost` beginnen (alles andere wird ignoriert).

**Anmeldung** (Authorization Code Flow mit PKCE, Systembrowser):
1. Auf `127.0.0.1` einen freien Port `P` öffnen (zusätzlich `[::1]:P`, wenn möglich).
2. `code_verifier` = 32 Zufallsbytes als Base64url ohne Auffüllung; `code_challenge` = Base64url(SHA-256(verifier))
   ohne Auffüllung; `state` = 16 Zufallsbytes als Hex.
3. Browser öffnen: `{Login}/{Tenant}/oauth2/v2.0/authorize?client_id=…&response_type=code&redirect_uri=http%3A%2F%2Flocalhost%3A{P}`
   `&response_mode=query&scope=Files.ReadWrite%20offline_access&state=…&code_challenge=…&code_challenge_method=S256&prompt=select_account`
4. Auf `GET /?code=…&state=…` warten. `state` muss stimmen; `error=…` → Meldung aus `error_description`. Antwort: kurze
   HTML-Seite („Anmeldung abgeschlossen“). Alle anderen Anfragen: 404. Abbruch nach 10 Minuten oder durch den Benutzer.
5. `POST {Login}/{Tenant}/oauth2/v2.0/token` (Formular): `client_id`, `grant_type=authorization_code`, `code`,
   `redirect_uri` (wie in 3), `code_verifier`, `scope` → JSON mit `access_token` und `refresh_token`.
6. `GET {Graph}/me/drive?$select=id,driveType,owner` → `Account` = `owner.user.displayName` (nur Anzeige; Fehler egal).

**Je Abgleich:** `POST …/token` mit `grant_type=refresh_token`, `refresh_token`, `client_id`, `scope` → `access_token`.
Enthält die Antwort ein neues `refresh_token`, wird es sofort gespeichert – aber nur, wenn dort noch das eben benutzte
liegt (wurde inzwischen getrennt oder neu verbunden, schreibt dieser Abgleich nichts zurück). Fehler `invalid_grant` oder
`interaction_required` → Status „OneDrive-Anmeldung erneuern“ (wie 401 bei Nextcloud).

**Datei:** `{Graph}/me/drive/root:/{RemotePath}` – jedes Pfadsegment URL-kodiert, alle Aufrufe mit
`Authorization: Bearer <access_token>`.
- Lesen: `GET {Datei}?select=id,eTag,@microsoft.graph.downloadUrl` → 404 = noch nicht vorhanden; sonst die
  `@microsoft.graph.downloadUrl` (muss `https://` sein) **ohne** Authorization abrufen → Inhalt. ETag = Eigenschaft `eTag`.
  Fehlt die Eigenschaft: `GET {Datei}:/content` (mit Authorization) → 302 mit `Location` → diese Adresse ohne Authorization
  abrufen.
- Schreiben: `PUT {Datei}:/content` mit `Content-Type: application/octet-stream`; vorhandene Datei mit Kopfzeile
  `If-Match: <eTag>`, neue Datei mit `?@microsoft.graph.conflictBehavior=fail`. 200/201 → `eTag` aus der JSON-Antwort.
  412 oder 409 → Konflikt (nächster Versuch). `If-Match` ist für diesen Aufruf nicht zugesichert – den Schutz vor
  gleichzeitigem Schreiben leistet das Nachsehen (1 s warten wie bei Nextcloud).
- Ordner: vor dem ersten Hochladen jeden Elternordner anlegen – `POST {Graph}/me/drive/root/children` bzw.
  `POST {Graph}/me/drive/root:/{Elternpfad}:/children` mit `{"name":"…","folder":{},"@microsoft.graph.conflictBehavior":"fail"}`;
  201 und 409 (vorhanden) sind in Ordnung.
- 401 → Anmeldung erneuern; 403 → Zugriff verweigert; 507 → Speicher voll.

Tests: Simulator `tools/mock_onedrive.py` (Anmeldung mit PKCE-Prüfung, Token-Erneuerung mit Wechsel des Refresh-Tokens,
Graph-Dateizugriff, `POST /_sticky` und `POST /_inject?path=…` wie beim Nextcloud-Simulator).

### 6.4 Einrichten
- Menü „Mehr“: „OneDrive verbinden …“ → Weg wählen. Ordner-Weg: Datei wählen/bestätigen. Direkt: Anwendungs-ID und
  Mandant eingeben → Anmeldung im Browser → Pfad (Vorschlag `RemoteManagerIntegriert/vault-integriert.rmv`). Danach wie §4.5: Master-Passwort
  bestätigen (Hinweis bei weniger als 12 Zeichen), verknüpfte Schlüsseldateien anbieten, sofort abgleichen.
- Sperrbildschirm ohne lokalen Tresor: „Aus OneDrive laden“ (Ordner-Weg: Datei wählen; Direkt: Anmeldung + Pfad).
- „OneDrive trennen“: Konfiguration und Refresh-Token lokal löschen (die Datei in OneDrive bleibt).
