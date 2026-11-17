# Ordner und Nextcloud-Abgleich – gemeinsame Spezifikation (C# und Rust)

Beide Versionen (C# und Rust) MÜSSEN sich exakt daran halten,
weil sie denselben Tresor lesen, schreiben und über Nextcloud abgleichen.

## 1. Datenmodell-Erweiterungen (im verschlüsselten Tresorinhalt)

Neue Felder werden jeweils **am Ende** der bestehenden Klasse/Elementliste angehängt (ältere Programmstände ignorieren sie).

| Element | Neu | Format | Bedeutung |
|---|---|---|---|
| `Credential` | `<Modified>` | Zeitstempel UTC, siehe §1.1 | letzte inhaltliche Änderung dieser Anmeldung |
| `Connection` | `<Modified>` | Zeitstempel UTC | letzte inhaltliche Änderung (NICHT bei „Zuletzt verbunden“) |
| `RemoteManagerData` | `<Folders><Folder>Pfad</Folder>…</Folders>` | Liste von Ordnerpfaden | ausdrücklich angelegte Ordner (auch leere) |
| `RemoteManagerData` | `<Deleted><Tombstone Id="…" When="…" />…</Deleted>` | Liste | Löschmarken |
| `RemoteManagerData` | `<SettingsModified>` | Zeitstempel UTC | letzte Änderung an Standard-Einstellungen, Standard-Zugangsdaten, CredentialCleanup, RdpLaunchMode |

Reihenfolge der Elemente in `RemoteManagerData` danach: … `RdpLaunchMode`, `Folders`, `Deleted`, `SettingsModified`.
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
- Löschmarken älter als 180 Tage werden beim Speichern entfernt.

### 1.3 Wann `Modified` gesetzt wird
- Neu anlegen, bearbeiten (Dialog „Speichern“), duplizieren, importieren, Ordner verschieben/umbenennen (betroffene Verbindungen),
  Anmeldung im Zugangsdaten-Dialog geändert (nur tatsächlich geänderte Einträge; Vergleich aller Felder außer Modified).
- Verbinden (LastUsed) ändert `Modified` NICHT.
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
     `LastUsed = max(lokal, entfernt)`. Danach dieselbe Löschmarken-Prüfung wie oben.
   - Reihenfolge der Liste: lokale Reihenfolge, neue entfernte Einträge hinten anhängen.
3. Einstellungen (RdpDefaults, SshDefaults, DefaultRdpCredentialId, DefaultSshCredentialId, CredentialCleanup,
   RdpLaunchMode, SettingsModified): komplett von der Seite mit neuerem `SettingsModified` (Gleichstand: lokal).
4. `Folders`: Vereinigung beider Listen, ohne Pfade mit Löschmarke `folder:<Pfad>` – außer es gibt `folder+:<Pfad>` mit
   echt neuerem `When` (Ordner nach dem Löschen neu angelegt).
5. `Version` = Maximum.
6. Danach Verweise reparieren: `CredentialId`/`Default*CredentialId` auf nicht vorhandene Anmeldungen → Standard (`""`).

## 4. Nextcloud-Verbindung

### 4.1 Lokale Konfiguration (außerhalb des Tresors, wird vor dem Entsperren gebraucht)
Datei `nextcloud.xml` im lokalen Ordner (Windows `%LOCALAPPDATA%\RemoteManager`, Linux `~/.local/share/remote-manager`),
**je Tresor** (Dateiname `nextcloud-<TresorId>.xml`, TresorId wie beim Auto-Entsperren: SHA-256 des Tresorpfads in
Kleinbuchstaben, erste 8 Bytes als Hex in Großbuchstaben):

```xml
<NextcloudConfig>
  <Server>https://cloud.example.de</Server>      <!-- ohne Schrägstrich am Ende -->
  <User>loginName aus der Anmeldung</User>
  <RemotePath>RemoteManager/vault.rmv</RemotePath>
  <ETag>"…"</ETag>                                <!-- ETag des zuletzt abgeglichenen Stands, leer = nie -->
  <Pending>true|false</Pending>                    <!-- lokale Änderungen noch nicht hochgeladen -->
</NextcloudConfig>
```
Das App-Passwort liegt NICHT in dieser Datei: Windows DPAPI (CurrentUser) in `nextcloud-<TresorId>.bin`, Entropie
`RemoteManager|Nextcloud|<voller Tresorpfad klein>`; Linux `secret-tool store … application remote-manager nextcloud <TresorId>`.
Nur `https://` zulassen (Ausnahme `http://localhost`/`http://127.0.0.1` für Tests).

### 4.2 Anmeldung (Nextcloud Login Flow v2)
1. `POST {Server}/index.php/login/v2` (Header `User-Agent: RemoteManager`) → JSON `{"poll":{"token":"…","endpoint":"…"},"login":"…"}`.
2. `login`-URL im Browser öffnen.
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
Ergänzungen (beide Versionen):
- „Inhaltlich gleich“ = Listen nach Id/Schlüssel sortiert verglichen. Entspricht das Merge-Ergebnis dem entfernten Stand,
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
- Wann: nach dem Entsperren, ca. 2 s nach jedem lokalen Speichern (Pending=true setzen), per Knopf „Jetzt abgleichen“,
  beim Aktivieren des Fensters wenn der letzte Abgleich > 2 min her ist.
- Fehler (offline, 401, 5xx) blockieren nie die Arbeit: lokale Kopie bleibt maßgeblich, Status zeigt den Fehler,
  nächster Versuch beim nächsten Anlass. 401 → Hinweis „Nextcloud-Anmeldung erneuern“.

### 4.5 Einrichten / Neuer Rechner
- „Nextcloud verbinden“ (Menü Mehr): Server eingeben → Login Flow → Pfad (Vorschlag `RemoteManager/vault.rmv`) →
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
