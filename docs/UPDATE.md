# Automatische Updates

Der Remote Manager hält sich selbst aktuell. Quelle sind nur die Releases dieses Repositorys auf GitHub; die Adresse steht fest im Programm
(`src/update.rs`, `REPO`). Es gibt keinen Dienst und keinen dauerhaft laufenden Helfer, und es sind keine Administratorrechte nötig.

## 1. Was der Benutzer sieht

- **Einstellungen → Allgemein → Updates:** installierte Version, „Automatisch aktualisieren“ (anfangs an, gilt nur für diesen Rechner), „Jetzt suchen“,
  „Jetzt aktualisieren“.
- **Statuszeile:** „Version X bereit – jetzt aktualisieren“. Wer nichts tut, bekommt die neue Version beim nächsten Beenden.
- Danach einmal kurz: „Aktualisiert auf Version X“.

Ausgeschaltet geht keine Anfrage hinaus; „Jetzt suchen“ und „Jetzt aktualisieren“ funktionieren weiter.

| Installiert als | Verhalten |
|---|---|
| Windows, mit dem Setup | lädt das Setup derselben Fassung (mit oder ohne RustDesk) und führt es still im selben Ordner aus |
| Linux x86_64, beschreibbarer Ordner (`~/.local/bin`, entpacktes tar.gz) | ersetzt die drei Programme aus dem tar.gz derselben Fassung |
| Linux aus einem Paket (`/usr`, `/nix`, `/app`, `/snap`), Ordner nicht beschreibbar, anderer Prozessor | nur Hinweis mit Knopf zur Release-Seite |
| Windows ohne Setup, Bauordner | nur Hinweis |

## 2. Suchen und laden (`src/update.rs`)

15 Sekunden nach dem Start und danach höchstens einmal je Kalendertag, auch über Neustarts hinweg: `api.github.com/repos/…/releases/latest`.
Ohne Antwort versucht er es still nach einer Stunde wieder. Gesendet wird nur die Anfrage mit `RemoteManagerIntegriert/<Version>` als User-Agent.

- Nur HTTPS mit Zertifikatsprüfung (TLS 1.2 oder neuer), auch bei Weiterleitungen, mit Zeitlimit und höchstens 250 MB.
- Nur ein Tag der Form `vX.Y.Z` mit einer höheren Version zählt; verglichen werden Zahlen. Vorabversionen und Entwürfe nie.
- Geladen wird nur die Datei mit dem erwarteten Namen. Ihre SHA-256-Summe muss in `SHA256SUMS` desselben Releases genau einmal stehen und stimmen,
  sonst wird sie gelöscht und nichts geändert.

Die Prüfsumme schützt vor beschädigten und vertauschten Dateien. Sie schützt nicht, wenn jemand das GitHub-Konto übernimmt und ein eigenes Release
veröffentlicht: Das Konto braucht deshalb eine Anmeldung mit zweitem Faktor.

## 3. Einspielen und Rückweg (`src/update/einspielen.rs`)

Alles liegt im lokalen Datenordner unter `update`: `neu` (geprüft, bereit), `alt` (aufgehobene alte Programme), `stand.json`. Tresor und Einstellungen
liegen woanders und werden nicht angefasst.

1. Eingespielt wird nur, wenn das Hauptfenster zugeht (Beenden oder „Jetzt aktualisieren“) oder beim nächsten Start, und nur ohne offene Verbindung,
   Claude-Sitzung, Freigabe mit verbundener Gegenstelle oder laufenden Abgleich. Fremd gestartete Sitzungsfenster zählen mit.
2. Das Hauptprogramm vermerkt nichts selbst, sondern startet die **alte Version aus `alt`** als kurzlebigen Helfer (`--update-helfer`) und endet.
3. Der Helfer nimmt eine Sperre (nur eine Instanz aktualisiert), prüft die Summe noch einmal, vermerkt das Einspielen und ersetzt die Programme. Jede
   Datei wird daneben geschrieben, auf den Datenträger gebracht und dann in einem Schritt umbenannt, das Hauptprogramm zuletzt.
   Der Claude-Zugriff (`remote-manager-integriert-cli mcp`) darf dabei weiterlaufen; er arbeitet bis zu seinem Neustart mit der alten Datei.
4. Das neue Programm macht einen Probestart ohne sichtbares Fenster und ohne Tresor (`--probestart`). Scheitert er, geht es sofort zurück; scheitert er auch mit
   der alten Version (Windows fährt herunter, Sitzung abgemeldet), zählt das nicht gegen die neue. Dann wird es gestartet. Steht sein Fenster nicht innerhalb von zwei Minuten oder endet
   es vorher, legt der Helfer die alten Programme zurück, startet die alte Version und sperrt die neue: Sie wird nicht noch einmal versucht.
   Beim Einspielen während des Beendens sieht der Helfer beim nächsten Start zu.
5. Bricht alles ab (Strom weg), liegt unter jedem Namen eine vollständige Datei. Der nächste Start stellt gemischte Stände aus `alt` richtig.

Grenze: Eine neue Version, die startet und ihr Fenster zeigt, gilt als gelungen. Fehler danach holt nichts automatisch zurück.
Ein Setup aus einem früheren Release lässt sich jederzeit von Hand darüber installieren; „Automatisch aktualisieren“ dann ausschalten.

## 4. Ein Release machen

Die Versionsnummer steht nur in `Cargo.toml` (danach einmal `cargo check`, das zieht `Cargo.lock` nach). Die Dateinamen bleiben immer gleich:

| Datei | Inhalt |
|---|---|
| `RemoteManagerIntegriert-Setup.exe` | Windows, mit RustDesk |
| `RemoteManagerIntegriert-ohne-RustDesk-Setup.exe` | Windows, ohne RustDesk |
| `RemoteManagerIntegriert-Linux-x86_64.tar.gz` | Linux, mit RustDesk |
| `RemoteManagerIntegriert-ohne-RustDesk-Linux-x86_64.tar.gz` | Linux, ohne RustDesk |
| `SHA256SUMS` | Prüfsummen aller vier |

```bash
git push origin HEAD:release/0.13.0      # GitHub baut alles, siehe .github/workflows/setups.yml
gh run watch                              # etwa 20 bis 30 Minuten
gh run download --name setups --dir dist-release
gh release create v0.13.0 --target main --title "0.13.0" --notes-file notizen.md dist-release/*
```

Erst alle Dateien, dann veröffentlichen: `gh release create` lädt sie als Entwurf hoch und schaltet ihn danach frei. Fehlt eine Datei, meldet das
Programm nur, dass das Release unvollständig ist.

Von Hand geht es auch: `./build-windows-wsl.sh`, `./build-linux.sh paket`, `./build-linux.sh paket --ohne-rustdesk`, zuletzt `build-installer.ps1`
unter Windows, das die Setups baut und `dist\SHA256SUMS` über alles schreibt.

## 5. Prüfen

`cargo test update::` prüft gegen einen Server im Testprozess: neue, gleiche und ältere Version, falsche und fehlende Prüfsumme, abgebrochener Download,
kein Internet, Archiv mit bösartigen Pfaden, Rückweg, unterbrochenes Einspielen, offene Sitzungen, unveränderte Nutzerdaten.

Für den ganzen Weg mit echten Programmen gibt es das Feature `updatetest`. So ein Testbau nimmt mit `RM_UPDATETEST_URL=http://127.0.0.1:<Port>` einen
Server auf diesem Rechner (`/latest`, `/download/<Tag>/<Datei>`) und benutzt eigene Ordner und einen eigenen Eintrag unter „Apps“
(`RemoteManagerIntegriert-Updatetest`), das Setup dazu baut `build-installer.ps1 -Updatetest`. In fertigen Programmen ist beides nicht enthalten:
`tools/kern-pruefen.sh` bricht den Bau sonst ab.
