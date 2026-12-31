# Remote Manager Integriert (Windows + Linux/KDE)

RDP-, SSH- und **RustDesk**-Verbindungen samt Zugangsdaten in einem verschlüsselten Tresor verwalten und **echte** Sitzungen
starten. RustDesk-Sitzungen laufen **im Programm selbst**, dafür ist der Quellcode von RustDesk eingebaut; RDP auf Wunsch ebenso (IronRDP). Eigene Version des
[Remote Managers](https://github.com/Der-Daniel1980/Remote-Manager-Rust), Stand 0.9.1. „Integriert“ ist ein Arbeitsname.

Freie Software unter der [AGPL-3.0](LICENSE), siehe „Lizenz“. **Inoffizielles, unabhängiges Projekt: kein offizielles Produkt von RustDesk oder Devolutions** und
nicht mit ihnen verbunden. Es gibt zwei Setups, **mit und ohne RustDesk**, aus demselben Quellcode ([docs/MODULE.md](docs/MODULE.md)). Enthalten ist RustDesk 1.5.5 (genauer Stand: [`kern/STAND`](kern/STAND)) mit eigenen Änderungen in [`kern/patches`](kern/patches).

| | Windows | Linux (KDE) |
|---|---|---|
| RDP | `mstsc` (ohne Sicherheitswarnung über Default.rdp) | FreeRDP (`xfreerdp3`/`xfreerdp`), Kennwort per `/from-stdin` (nicht in der Prozessliste) |
| RDP, wählbar | eigenes Fenster mit IronRDP ([docs/RDP.md](docs/RDP.md)) | ebenso (x86_64) |
| Auswahl für alle RDP-Verbindungen | links unten „RDP mit …“ oder Einstellungen → RDP; ohne mstsc automatisch IronRDP | ebenso; ohne FreeRDP automatisch IronRDP |
| SSH | OpenSSH im Windows Terminal | OpenSSH in Konsole (neuer Tab), sonst x-terminal-emulator/gnome-terminal/xterm |
| RustDesk | eigene Fenster für Fernsteuerung, Dateien und Terminal, ohne installiertes RustDesk | ebenso (x86_64; Fernsteuerung unter Wayland über XWayland) |
| Kennwort/Passphrase | SSH_ASKPASS, je höchstens einmal; bei RustDesk aus dem Tresor, sonst fragt das Sitzungsfenster | ebenso; bei RDP fragt das Programm, wenn kein Kennwort gespeichert ist |
| Automatisch entsperren | DPAPI (Windows-Konto) | Secret Service – KWallet / GNOME Keyring (`secret-tool`) |
| Ablage | `%APPDATA%\RemoteManagerIntegriert\vault.rmv` | `~/.config/remote-manager-integriert/vault.rmv` |

## Neben den anderen Fassungen

Es gibt drei Fassungen: den Remote Manager ohne RustDesk, den „Remote Manager RustDesk“ (startet den installierten Client) und diese.
Alle drei lassen sich nebeneinander installieren und gleichzeitig benutzen. Getrennt sind Programmname, Installationsordner,
Verknüpfungen, Deinstallation, Tresor, lokale Daten und der Vorschlag für die Abgleichsdatei
(`RemoteManagerIntegriert/vault-integriert.rmv`). Auch ein installiertes RustDesk bleibt unberührt: Der eingebaute Kern hat seinen
eigenen Datenordner und liest weder dessen ID noch Schlüssel oder Einstellungen.

**Warum getrennt?** Die anderen Fassungen kennen die neuen Felder nicht und würden sie beim Speichern verlieren. Die
Tresordateien tragen deshalb verschiedene Kennungen: Keines der Programme öffnet oder überschreibt den Tresor eines anderen,
auch nicht beim Abgleich über Nextcloud oder OneDrive.

**Vorhandene Verbindungen übernehmen:** Beim ersten Start legt „Aus Remote Manager übernehmen …“ den neuen Tresor an und füllt
ihn gleich; er bekommt dasselbe Master-Passwort. „Aus Nextcloud laden“ und „Aus OneDrive laden“ erkennen einen Tresor des
Remote Managers und bieten dasselbe an. Später geht es über „Mehr → Aus Remote Manager übernehmen …“: Das liest dessen Tresor
nach Eingabe seines Master-Passworts und kopiert Verbindungen, Zugangsdaten und Ordner, auf Wunsch auch die
Standard-Einstellungen. Die Datei wird dabei nur gelesen. Ein zweiter Lauf holt nur, was noch fehlt.

## Installieren (Windows)

| Setup | Inhalt |
|---|---|
| `RemoteManagerIntegriert-Setup.exe` | RDP, SSH und RustDesk |
| `RemoteManagerIntegriert-ohne-RustDesk-Setup.exe` | RDP und SSH, ohne jeden Teil von RustDesk |

Eines davon starten (selbst bauen: siehe „Windows bauen“). Die eine Fassung ersetzt die andere, der Tresor bleibt: Vorhandene RustDesk-Verbindungen
bleiben auch ohne RustDesk erhalten und sind nach einem Wechsel zurück wieder da ([docs/MODULE.md](docs/MODULE.md)). Installiert wird nur für das eigene
Benutzerkonto (`%LOCALAPPDATA%\Programs\RemoteManagerIntegriert`, keine
Administratorrechte); ein Update geht genauso. Ein vorhandener Tresor bleibt bei Installation, Update und Deinstallation
unverändert. Das Setup ist nicht signiert – Windows SmartScreen warnt deshalb eventuell („Weitere Informationen → Trotzdem
ausführen“); die Prüfsumme steht in `SHA256SUMS`. Still installieren: `/S`, dazu `/D=<Ordner>`, `/NODESKTOP`, `/NOSTART`.

## Updates

Ab Version 0.13.0 aktualisiert sich das Programm selbst: Höchstens einmal täglich sieht es bei GitHub nach, lädt eine neue Version im Hintergrund, prüft
ihre Prüfsumme und spielt sie beim Beenden ein, nie während einer Verbindung. Startet die neue Version nicht, kommt von selbst die alte zurück.
Schalter, „Jetzt suchen“ und „Jetzt aktualisieren“: „Einstellungen → Allgemein“. An GitHub geht nur die Anfrage mit Programmname und Version.
Installationen vor 0.13.0 einmal von Hand aktualisieren. Einzelheiten, Sicherheit und Ablauf eines Releases: [docs/UPDATE.md](docs/UPDATE.md).

## Bedienung

![Hauptfenster](docs/bilder/hauptfenster-hell.png)

- **Verbinden:** Doppelklick, Enter oder der Knopf „Verbinden“ (in der Zeile unter der Maus und im Detailbereich rechts). Ist zu der Verbindung schon ein Fenster offen,
  wird vorher gefragt: noch eine neue aufbauen oder (Windows) das offene nach vorn holen. SSH fragt nicht, dort sind mehrere Terminals üblich.
  Nach einem Neustart des Remote Managers zählen nur Fenster, die er seitdem geöffnet hat.
- **Suchen:** einfach lostippen. Gesucht wird in allen Ordnern; der erste Treffer ist gleich gewählt, Enter verbindet.
- **Zuletzt verwendet** (links oben) zeigt die 20 zuletzt geöffneten Verbindungen.
- **Diesen PC freigeben** (links unten, anfangs aus): Andere verbinden sich mit ihrem RustDesk hierher, ohne dass hier eines installiert ist. Eingeschaltet stehen dort
  eigene ID und Einmalkennwort. Wer kein Kennwort hat, fragt an: Ein Fenster bietet „Annehmen“ und „Ablehnen“, danach „Trennen“. Voraussetzung ist der eigene
  Server unter „Einstellungen → RustDesk“. Das geht, solange der Remote Manager läuft; Dateien und Terminal werden nicht freigegeben ([docs/KERN.md](docs/KERN.md)).
- **Claude-Zugriff** (links unten, anfangs aus): Claude darf einzeln freigegebene Geräte im Hintergrund ansehen und bedienen, ohne deine Maus und Tastatur. Vor
  jeder Sitzung fragt das Hauptfenster (Bild, Terminal und Dateien auf Wunsch zusammen, mit Haken je Art), danach steht dort, was Claude tut, mit „Beenden“ und „Zusehen“ (Fenster mit dem Bild, das Claude gerade sieht). In die Claude-Desktop-App trägt sich das Programm auf Knopfdruck ein. Einrichtung, Sicherheit und Grenzen: [docs/CLAUDE-ZUGRIFF.md](docs/CLAUDE-ZUGRIFF.md).
- **RustDesk-Geräte** haben zusätzlich „Dateien“ und „Terminal“, im Detailbereich und per Rechtsklick. Beides öffnet eigene Fenster.
  Die Liste zeigt, ob ein Gerät gerade **online** ist (grüner Punkt), sonst, soweit bekannt, wann es zuletzt online war ([docs/RUSTDESK.md](docs/RUSTDESK.md) §3.4).
- **Detailbereich:** Host, Benutzer und Kennwort kopieren, bearbeiten, duplizieren, löschen, Notizen lesen.
- **Mehrere auf einmal:** Strg- oder Umschalt-Klick, Strg+A; dann „Alle verbinden“, verschieben oder löschen.

| Taste | Wirkung |
|---|---|
| Pfeiltasten, Bild auf/ab, Pos1, Ende | durch die Liste (mit Umschalt: Auswahl erweitern) |
| Enter | verbinden |
| Strg+F / Esc | Suche öffnen / leeren |
| Strg+N, Strg+Umschalt+N | neue RDP- bzw. SSH-Verbindung |
| F2, Strg+D, Entf | bearbeiten, duplizieren, löschen |
| Strg+L | Tresor sperren |

## Ordner mit Unterordnern

Links steht der Ordnerbaum (z. B. „Firma Muster“ → „Domaincontroller“, „Fileserver“), in der Mitte die Verbindungen des
gewählten Ordners samt Unterordnern. Ordner anlegen über „Neue Verbindung → Ordner“, das Plus im Baum oder Rechtsklick
(Unterordner, umbenennen/verschieben, löschen – nur leere). Verbindungen auf einen Ordner ziehen oder per Rechtsklick →
„Verschieben nach“.
Ein Klick auf eine Ordner-Überschrift in der Liste klappt ihre Verbindungen ein oder aus, Rechtsklick → „Alle Ordner einklappen“ bzw.
„ausklappen“ alle auf einmal. Das bleibt auf diesem Rechner gemerkt und wird nicht abgeglichen. Die Suche zeigt auch Treffer aus eingeklappten Ordnern.
Intern ist der Ordner ein Pfad wie `Firma Muster / Domaincontroller`.

## RustDesk

**Ein- und ausschalten:** „Einstellungen → RustDesk → RustDesk verwenden“. Ausgeschaltet ist alles dazu ausgeblendet: Verbindungen, „RustDesk-Geräte“
und das Anlegen. Verbindungen und Serverangaben bleiben im Tresor und sind nach dem Einschalten wieder da. Die Wahl steht im Tresor und
gilt nach dem Abgleich auch auf den anderen Rechnern.

**Verbindung anlegen:** „Neue Verbindung → RustDesk-Gerät (ID)“, statt des Hosts die RustDesk-ID eintragen (mit oder ohne
Leerzeichen).

**Verbinden** öffnet ein eigenes Sitzungsfenster. Vorher einmal unter „Einstellungen → RustDesk“ den **eigenen** Server eintragen:
Adresse, öffentlicher Schlüssel und, falls abweichend, die Relay-Adresse. Die öffentlichen RustDesk-Server werden nie benutzt.

- Das Kennwort fragt das Fenster ab und behält es nur für diese Sitzung. Auf Wunsch steht das **feste Kennwort** des Geräts verschlüsselt im Tresor:
  „Verbindung bearbeiten → Kennwort im Tresor speichern“, anfangs aus. Es gilt für Bild, Dateien und Terminal, wird mit dem Tresor abgeglichen und gehört zu genau
  dieser ID und diesem Server: Ändert sich eins davon, wird wieder gefragt.
- Das gespeicherte Kennwort gilt nach der ersten Anmeldung für genau dieses Gerät, auf allen PCs mit demselben Tresor. Ist das Gerät noch nicht bekannt, zeigt
  das Fenster vorher den Fingerabdruck und fragt, ob das Kennwort dorthin soll.
- An ein bekanntes Gerät geht es je Fenster einmal von selbst an das Gerät. Ist es falsch, fragt das Fenster. Bei geändertem Geräteschlüssel oder ohne
  Verschlüsselung geht es gar nicht hinaus. Es steht nie auf einer Befehlszeile, in einem Protokoll oder in der Ausgabe der Kommandozeile. Einmalkennwörter
  gelten in RustDesk nur für eine Verbindung und lohnen das Speichern nicht.
- Oben: Zustand der Verbindung (verschlüsselt, direkt oder über Relay, Verzögerung), Bildgröße („Eingepasst“ oder 50 bis 300 %, 100 % = 1:1), bei mehreren Bildschirmen die Auswahl 1, 2, …, „Strg+Alt+Entf“, gemeinsame Zwischenablage, Vollbild, „Trennen“.
- **Vollbild:** Die Leiste blendet sich nach drei Sekunden aus. Der kleine Griff in der Mitte des oberen Rands holt sie zurück, dort lässt sich das
  Vollbild auch beenden oder das Fenster minimieren.
- **Zwischenablage:** Kopierter Text und kopierte Bilder stehen auf beiden Seiten bereit, solange die Sitzung offen ist – auch, was in anderen
  Programmen dieses Rechners kopiert wird. Was schon vor dem Verbinden kopiert war, geht nicht mit. Der Knopf in der Leiste schaltet das ab oder
  wieder ein (dann geht der aktuelle Inhalt gleich mit); die Wahl gilt je Gerät. Dateien gehen nicht über die Zwischenablage, sondern über „Dateien“.
- Solange der Zeiger über dem Bild steht, gehen alle Tasten an das Gerät, auch Windows-Taste und Alt+Tab. Zeiger nach oben auf die
  Leiste bewegen, um wieder lokal zu tippen.
- Sitzungen laufen weiter, wenn das Hauptfenster geschlossen oder der Tresor gesperrt wird.
- Eine unverschlüsselte Verbindung kommt nur nach ausdrücklicher Bestätigung zustande, und gar nicht bei einem Gerät, das sich früher schon mit Schlüssel gemeldet hat.
- Meldet sich ein Gerät mit einem anderen Schlüssel als beim letzten Mal, zeigt das Fenster beide Fingerabdrücke und fragt nach, bevor es ein Kennwort schickt.
- Nimmt jemand am Gerät die Verbindung an, während hier das Kennwortfeld offen ist, geht es von selbst weiter, sobald hier kurz nichts getippt wird. So landet kein angefangenes Kennwort auf dem Gerät.

**Dateien:** links dieser PC, rechts das Gerät. Dateien und Ordner wählen (Strg- und Umschalt-Klick) und in die andere Richtung übertragen; unten stehen Fortschritt und „Abbrechen“.
- Gibt es eine Datei am Ziel schon, fragt das Fenster: ersetzen oder behalten, auf Wunsch für alle weiteren in dieser Richtung.
- Neuer Ordner, Umbenennen (F2) und Löschen (Entf) gehen auf beiden Seiten. Gelöscht wird erst nach Rückfrage, dann endgültig und ohne Papierkorb.
- Bricht eine Übertragung ab, bleibt keine halbe Datei liegen. Verknüpfungen innerhalb von Ordnern werden ausgelassen.

**Terminal:** eine Shell auf dem Gerät. Strg+C kopiert, wenn etwas markiert ist, sonst bricht es ab; Strg+V fügt ein, bei mehreren Zeilen erst nach Rückfrage.
Ausgaben des Geräts können die Zwischenablage nicht ändern und keine Links öffnen. Die Maus wird nicht an Programme im Terminal gemeldet; Zeichen ohne passende
Schrift (z. B. chinesische) erscheinen als Kästchen.

Noch nicht dabei: mehrere Bildschirme gleichzeitig und Ton.

**Installierter Client:** wird nur noch auf Wunsch gebraucht („Im installierten RustDesk öffnen“ im Rechtsklick-Menü) und für „Dateien“ und „Terminal“ bei Geräten,
die mit IP-Adresse oder als `ID@Server` eingetragen sind (Terminal ab Client 1.4.3). Er wird an den üblichen Orten gesucht; sonst unter
„Einstellungen → RustDesk“ den Pfad angeben (gilt nur für diesen Rechner). Er nimmt ein Kennwort nur über die Befehlszeile an, und die ist
für andere Programme sichtbar. Der Remote Manager übergibt deshalb keins, der Client fragt selbst.

**Geräte vom RustDesk-Server** (Server Pro oder der freie [sctgdesk-server](https://github.com/sctg-development/sctgdesk-server)): Unter
„Einstellungen → RustDesk“ die Adresse der API eintragen und anmelden, entweder **im Browser** (Single Sign-On, z. B. Keycloak) oder mit
**Benutzername und Kennwort**. Das Kennwort wird nicht gespeichert, nur das Token, das der Server dafür ausstellt, verschlüsselt im Tresor. Läuft
die Anmeldung ab, dort neu anmelden. Bei Server Pro geht statt der Anmeldung auch ein Token aus der Web-Konsole. „RustDesk-Geräte“ zeigt dann Geräteliste und
Adressbücher:

- suchen, ankreuzen, übernehmen – auf Wunsch in Unterordner je Gerätegruppe bzw. Adressbuch,
- schon vorhandene Geräte sind markiert und werden nicht doppelt angelegt,
- „Vorhandene abgleichen“ holt neue IDs, Namen und Notizen. Was du selbst geändert hast (Ordner, Name, Notizen), bleibt; ein
  auf dem Server gelöschtes Gerät wird nur genannt, nicht gelöscht.

Der Server wird nur gelesen. Das Token liegt nur im verschlüsselten Tresor. Kennwörter aus den Adressbüchern werden nicht
übernommen. Ohne https verlangt das Programm eine ausdrückliche Bestätigung.

**Stand 23.12.2026:** Fernsteuerung, Dateien und Terminal sind unter Linux gegen einen eigenen Testserver (`hbbs`/`hbbr`) und eine Gegenstelle mit RustDesk 1.5.5 für Linux geprüft, Anmeldung,
Geräteliste und Adressbücher gegen einen eigenen sctgdesk-server mit nachgestelltem Anmeldedienst. Noch nicht geprüft: Dateien und Terminal unter Windows, eine Gegenstelle mit Windows, ein
echtes Keycloak und ein RustDesk-Server Pro (nur gegen den mitgelieferten Simulator).
Einzelheiten: [docs/KERN.md](docs/KERN.md) (eingebaute Sitzung), [docs/RUSTDESK.md](docs/RUSTDESK.md) (Tresor, Server, Client).

## Nextcloud – überall dieselben Verbindungen

„Mehr → Nextcloud verbinden“: Adresse eingeben, im Browser anmelden (Nextcloud Login Flow – die Nextcloud erzeugt ein eigenes
App-Passwort, dein Nextcloud-Kennwort tippst du nur auf der Nextcloud-Seite). Öffnet sich kein Browser, hilft „Adresse kopieren“. Danach wird der Tresor abgeglichen: nach dem
Entsperren, ca. 2 s nach jeder Änderung, beim Zurückkehren ins Fenster und über „Jetzt mit Nextcloud abgleichen“.
Änderungen mehrerer Rechner werden je Verbindung/Anmeldung zusammengeführt (neuere gewinnt, Löschungen wandern mit).
Neuer Rechner: im Startbildschirm „Vorhandenen Tresor aus Nextcloud laden“.

Sicherheit:
- In der Nextcloud liegt nur die **verschlüsselte** Tresordatei – Server und Admins sehen keine Inhalte. Deshalb beim Verbinden
  ein Master-Passwort mit mindestens 12 Zeichen verwenden (das Tool weist darauf hin).
- Das App-Passwort liegt unter Windows per DPAPI an dein Konto gebunden, unter Linux im Secret Service (KWallet); es lässt sich
  in der Nextcloud unter „Sicherheit → Geräte & Sitzungen“ jederzeit widerrufen.
- Nur `https://`; Zertifikate werden gegen den Zertifikatsspeicher des Systems geprüft (auch Firmen-Proxys). Die Verbindung
  läuft über das System-`curl`, Zugangsdaten gehen über stdin, nie über die Kommandozeile.
- Proxy: unter Windows wie in den Internetoptionen (PAC-Datei, automatische Suche oder fester Proxy samt Ausnahmen; Anmeldung
  am Proxy mit dem Windows-Konto), unter Linux `HTTPS_PROXY`/`NO_PROXY`. Eine gesetzte `HTTPS_PROXY` hat immer Vorrang.
  Prüfen im Firmennetz: `RM_PROXY_LIVE=https://<nextcloud> cargo test --test proxy_live -- --nocapture`.
- Verknüpfte Schlüsseldateien lassen sich mit „In den Tresor übernehmen“ (Zugangsdaten) bzw. beim Verbinden in den Tresor holen –
  dann sind sie auf allen Rechnern verfügbar.

## OneDrive – zusätzlich oder stattdessen

„Mehr → OneDrive verbinden“ bietet zwei Wege; beide meinen bei gleichen Vorgaben dieselbe Datei
(`RemoteManagerIntegriert/vault-integriert.rmv` in OneDrive), Nextcloud und OneDrive dürfen gleichzeitig verbunden sein:

- **OneDrive-Ordner auf diesem Rechner:** Die verschlüsselte Datei liegt im OneDrive-Ordner (Vorschlag unter Windows:
  `…\OneDrive - Firma\RemoteManagerIntegriert\vault-integriert.rmv`), den Transport übernimmt der OneDrive-Client. Keine Anmeldung im Programm.
  Unter Linux geht das mit jedem Ordner, den ein OneDrive-Client synchronisiert (z. B. `onedrive` von abraunegg, rclone).
- **Direkt mit Microsoft-Anmeldung:** Das Programm lädt selbst über Microsoft Graph hoch und herunter – auch ohne
  OneDrive-Client. Dafür braucht es einmalig eine **App-Registrierung** in Microsoft Entra (durch dich oder den Entra-Admin):
  Plattform „Mobilgerät- und Desktopanwendungen“ mit Umleitungs-URI `http://localhost`, delegierte Graph-Berechtigungen
  `Files.ReadWrite` und `offline_access`, kein Geheimnis. Im Dialog trägst du die Anwendungs-ID und den Mandanten ein
  (Domäne oder Verzeichnis-ID; `common` bei einer Registrierung für beliebige Konten) und meldest dich im Browser an.
  Auf dem Rechner bleibt nur ein Refresh-Token – unter Windows per DPAPI an dein Konto gebunden, unter Linux im Secret Service.
  **Stand 17.11.2026:** gegen den mitgelieferten Simulator getestet, noch nicht gegen ein echtes Microsoft-Konto
  (es gibt noch keine App-Registrierung).

Neuer Rechner: im Startbildschirm „Aus OneDrive laden“. Der Abgleich läuft wie bei Nextcloud (Inhalt entscheidet,
Zusammenführen je Eintrag); kommt über das eine Ziel etwas Neues, geht es anschließend auch an das andere.

Format und Regeln: [docs/SYNC.md](docs/SYNC.md).

## Bitwarden und Passbolt – Kennwörter aus dem Passwortmanager

Zugangsdaten können ihr Kennwort aus **Bitwarden** (privat, auch Vaultwarden) oder **Passbolt** (Firma) beziehen. Im Tresor
steht dann nur ein Verweis auf den Eintrag; geholt wird erst beim Verbinden (bzw. bei „Kennwort kopieren“). Zuordnung zu
Verbindungen und „Standard für RDP/SSH“ funktionieren wie bei allen Zugangsdaten. Bei Bitwarden kann ein Eintrag vom Typ
SSH-Schlüssel auch den Schlüssel liefern. Angebunden wird über die offiziellen Kommandozeilenprogramme der Hersteller –
Kennwörter laufen dabei nur über Umgebungsvariablen bzw. stdin, nie über die Befehlszeile.

Einrichten unter „Mehr → Passwortmanager …“:

- **Bitwarden:** [Bitwarden CLI](https://bitwarden.com/help/cli/) installieren (`bw.exe` neben den Remote Manager, in den
  `PATH` oder `npm install -g @bitwarden/cli`). Server nur bei EU-Konto oder eigenem Server angeben
  (`https://vault.bitwarden.eu`). Einmal je Rechner „Anmelden …“ – öffnet ein Konsolenfenster mit `bw login` (E-Mail,
  Master-Passwort, ggf. Code). Danach fragt der Remote Manager einmal je Sitzung nach dem Master-Passwort (oder merkt es
  auf Wunsch im Systemspeicher). Beim Sperren und Beenden wird die Bitwarden-Sitzung beendet (`bw lock`).
- **Passbolt:** [go-passbolt-cli](https://github.com/passbolt/go-passbolt-cli) installieren (`passbolt.exe`), Server-Adresse
  eintragen und den privaten Schlüssel aus dem Wiederherstellungs-Kit importieren (liegt verschlüsselt im Systemspeicher
  dieses Rechners). Zweiter Faktor: keiner, „Code bei jedem Zugriff abfragen“ oder „TOTP-Geheimnis hinterlegen“.
  „Verbindung testen“ prüft alles einmal durch.

Dann in „Zugangsdaten“ unter **Quelle** „Bitwarden“ bzw. „Passbolt“ wählen und „Eintrag wählen …“ – die Liste lässt sich
nach Name, Benutzer und Adresse durchsuchen. Die Domäne (RDP) und lokale Schlüsselangaben bleiben in den Zugangsdaten.

Einzelheiten: [docs/PASSWORTMANAGER.md](docs/PASSWORTMANAGER.md).

## Darstellung

![Dunkle Darstellung](docs/bilder/hauptfenster-dunkel.png)

Hell, Dunkel oder wie das System, dazu drei Schriftgrößen („Mehr → Darstellung“, Sonne/Mond oben rechts). Gemerkt
wird das je Rechner in `darstellung.txt` im lokalen Ordner. Farben und Abstände stehen an einer Stelle (`src/widgets.rs`,
`Palette`); ein Test prüft, dass jede Textfarbe auf ihrer Fläche mindestens 4,5:1 Kontrast hat. Wird das Fenster schmal
oder die Schrift groß, zeigt die Liste nur noch Name und Host – alles andere steht im Detailbereich; die Mindestgröße des Fensters
ist so gewählt, dass jeder Dialog hineinpasst (ebenfalls getestet).

Bildschirmfotos ohne Eingriff in Maus oder Einstellungen: `RM_GALLERY=<test-tresor> cargo test --bin remote-manager-integriert gallery -- --ignored`
(mit `RM_GALLERY_OUT=<bild.png>` schreibt es das Bild und beendet sich; Test-Tresor mit
`RM_MAKE_VAULT=<pfad> cargo test --test make_vault` anlegen, mit `RM_MAKE_VAULT_RUSTDESK=http://127.0.0.1:<port>` samt Zugang
zum Simulator `tools/mock_rustdesk.py`; weitere Schalter stehen am Test in `src/app.rs`).

## Automatisierung (CLI & UI Automation)

Der Remote Manager lässt sich von KI-Agenten und Skripten bedienen, ohne dass ein Mensch Dialoge bestätigen muss.
Die Regeln stehen in [docs/AUTOMATION.md](docs/AUTOMATION.md).

### Kommandozeile `remote-manager-integriert-cli`

Liegt neben `remote-manager-integriert` und arbeitet mit demselben Tresor – auch während das Fenster offen ist: Jeder Schreiber nimmt
eine kurze Schreibsperre, führt mit dem Stand auf der Platte zusammen und schreibt dann; das Fenster lädt Änderungen
binnen etwa 2 Sekunden nach. Entsperrt wird über die Auto-Entsperrung des Tresors, sonst über die Umgebungsvariable
`RM_MASTER_PASSWORD` (nie über die Kommandozeile). Die Ausgabe ist immer genau ein JSON-Objekt; Kennwörter, Passphrasen
und private Schlüssel stehen nie darin (von Schlüsseln nur der Fingerabdruck). Vor jeder Änderung entsteht eine Sicherung
unter `Sicherungen`.

```bash
remote-manager-integriert-cli status
remote-manager-integriert-cli list connections --folder "Zentrale / Server"
remote-manager-integriert-cli list credentials
remote-manager-integriert-cli list folders
remote-manager-integriert-cli add connection --type ssh --name web02 --host web02.firma.example --folder "Zentrale / Linux" --credential "Linux root"
remote-manager-integriert-cli set connection web02 --credential "Mein Konto" --port 2222
remote-manager-integriert-cli add credential --label "Dienstkonto" --user svc.backup --domain FIRMA
remote-manager-integriert-cli delete credential "Dienstkonto"          # verweigert, solange Verbindungen zugeordnet sind
remote-manager-integriert-cli delete credential "Dienstkonto" --force  # die Verbindungen nutzen danach den Standard
remote-manager-integriert-cli delete connection web02
remote-manager-integriert-cli add connection --type rustdesk --name Kasse --host "123 456 789" --folder "Kunden"
remote-manager-integriert-cli list rustdesk --search lager          # Geräte vom RustDesk-Server (Adresse und Token aus dem Tresor)
remote-manager-integriert-cli import rustdesk --id 123456789 --folder "Kunden"   # oder: --all --folder RustDesk --subfolders
remote-manager-integriert-cli sync rustdesk                         # übernommene Verbindungen auffrischen
remote-manager-integriert-cli mcp                                   # MCP-Server für Claude, siehe docs/CLAUDE-ZUGRIFF.md
remote-manager-integriert-cli backup
remote-manager-integriert-cli --vault /pfad/zur/kopie.rmv list connections   # anderer Tresor, z. B. eine Kopie zum Testen
remote-manager-integriert-cli list bitwarden                       # Einträge (ohne Kennwörter); Master-Passwort: gemerkt oder RM_BITWARDEN_PASSWORD
remote-manager-integriert-cli add credential --label "Privat NAS" --bitwarden <id>
remote-manager-integriert-cli set credential "Domänen-Admin" --passbolt <id>   # löscht das gespeicherte Kennwort
remote-manager-integriert-cli set credential "Domänen-Admin" --local           # zurück in den Tresor (Kennwort leer)
```

Hinweise: `--vault` steht vor dem Befehl. `set connection` braucht mindestens eine Feldangabe. Ein Kennwort nimmt
`add credential` nur mit `--password-stdin` über die Standardeingabe an (UTF-8, eine Zeile; in Windows PowerShell 5.1
für Umlaute vorher `$OutputEncoding = [Text.UTF8Encoding]::new()` setzen). Von den automatischen Sicherungen
(`<name>-cli-<Zeit>.rmv`) bleiben die 20 neuesten; `backup` legt eine bleibende Kopie an. Derselbe Tresor sollte immer
über denselben Pfad angesprochen werden – die Schreibsperre hängt an der Schreibweise des Pfads.

Zugangsdaten tragen in der Ausgabe zusätzlich `source` (`local`, `bitwarden`, `passbolt`) und `sourceId`. `list passbolt`
nimmt die Passphrase aus `RM_PASSBOLT_PASSPHRASE` (bei „Code abfragen“ den Code aus `RM_PASSBOLT_TOTP`), falls sie nicht
gemerkt ist.

| Exit-Code | Bedeutung | `error.code` |
|---|---|---|
| 0 | Erfolg | – |
| 1 | allgemeiner Fehler | `error` |
| 2 | falscher Aufruf | `usage` |
| 3 | Tresor fehlt oder lässt sich nicht entsperren | `no_vault`, `locked` |
| 4 | nicht gefunden | `not_found` |
| 5 | Name/Bezeichnung mehrdeutig (die Meldung nennt die Ids) | `ambiguous` |
| 6 | Zugangsdaten noch in Benutzung (ohne `--force`) | `in_use` |
| 7 | Schreibsperre nicht bekommen | `busy` |

### UI Automation

Die Oberfläche meldet jedes Bedienelement über die Windows-UI-Automation (unter Linux AT-SPI) mit **fester Kennung**
(AutomationId) und Namen; Dialoge und Rückfragen sind Teil des Fensters und blockieren nie – ein Klick per `Invoke` kehrt
sofort zurück. Rückfragen nennen das Objekt („Zugangsdaten „…“ löschen? N Verbindung(en) zugeordnet …“) und haben die
Knöpfe „Ja“ und „Nein“.

| Bereich | AutomationIds |
|---|---|
| Hauptfenster | `txtSearch`, `btnNew` (Menü: `btnNewRdp`, `btnNewSsh`, `btnNewRustDesk`, `btnNewFolder`), `btnTheme`, `btnLock`, `lblListTitle`, `btnSort`, `btnRustDeskDevices`, `btnOwnId` (darin `swShare`, `lblShareState`, `lblShareId`, `btnShareIdCopy`, `lblSharePassword`, `btnSharePasswordCopy`, `btnSharePasswordNew`, `btnShareServer`; für das installierte RustDesk `lblOwnId`, `btnOwnIdCopy`, `btnOwnIdOpen`), `btnRdpClient` (darin `optRdpSystem`, `optRdpBuiltin`), `btnCredentials`, `btnDefaults`, `btnMore`, `lblStatus`, `lnkUpdate` (nur wenn es eine neue Version gibt), `lblSyncNextcloud`, `lblSyncOneDrive`, `lblVault` |
| Detailbereich (nur wenn etwas gewählt ist) | `btnConnect`, `btnFiles` und `btnTerminal` (nur RustDesk), `btnEdit`, `btnDuplicate`, `btnDelete`, `btnConnMore` – bei mehreren gewählten nur `btnConnect` und `btnDelete` |
| Seitenleiste | `treeAll`, `treeRecent`, `treeLoose` (ohne Ordner), `treeFolder:<Pfad>` (Name: „Ordner (Anzahl)“), `btnTreeNewFolder` |
| Verbindungsliste | je Zeile `connItem:<Id>` mit dem Namen `Name: …; Ordner: …; Host: …; Typ: …; Anmeldung: …`, je Ordner-Überschrift `listGroup:<Pfad>` (Name: „Ordner (Anzahl), ausgeklappt“ bzw. „eingeklappt“; leerer Pfad = „Ohne Ordner“) |
| Zugangsdaten | `credItem:<Id>` (Name: „Bezeichnung (Benutzer)“), `btnCredNew`, `btnCredDuplicate`, `btnCredDelete`, `txtCredLabel`, `txtCredUser`, `txtCredDomain`, `txtCredPassword`, `chkCredShowPassword`, `btnCredKeyImport`, `btnCredKeyGenerate`, `btnCredKeyCopyPublic`, `btnCredKeyTake`, `btnCredKeyRemove`, `txtCredKeyFile`, `btnCredKeyBrowse`, `txtCredPassphrase`, `txtCredNotes`, `lblCredAssigned`, `btnCredApply`, `btnCredCancel` |
| Verbindung | `optConnRdp`, `optConnSsh`, `optConnRustDesk`, `txtConnName`, `txtConnHost`, `txtConnPort`, `txtConnFolder`, `chkStorePassword`, `txtConnPassword` und `btnShowConnPassword` (nur RustDesk), `cmbConnCredential`, `btnConnCredentials`, `txtConnNotes`, `btnConnSave`, `btnConnSaveConnect`, `btnConnCancel` |
| Einstellungen, Reiter RDP | `optRdpSystem`, `optRdpBuiltin`, `cmbDefaultCredentialRdp`, `btnApply` |
| Einstellungen, Reiter Allgemein | `lblVersion`, `chkAutoUpdate`, `btnSearchUpdate`, `btnUpdateNow` (nur wenn es eine neue Version gibt), `lblUpdate`, `btnApply` |
| Einstellungen, Reiter RustDesk | `chkUseRustDesk` (ausgeschaltet gibt es die übrigen Felder nicht), `txtRustDeskServer`, `chkRustDeskHttp`, `btnRustDeskLogin` (bei mehreren Anmeldediensten `btnRustDeskLogin:<Dienst>`), `btnRustDeskLoginCancel`, `btnCopyLoginUrl`, `btnRustDeskLoginForm`, `txtRustDeskUser`, `txtRustDeskPassword`, `btnRustDeskPasswordLogin`, `lblRustDeskLogin`, `txtRustDeskToken`, `txtRustDeskIdServer`, `txtRustDeskRelay`, `txtRustDeskKey`, `chkRustDeskRelay`, `txtRustDeskClient`, `btnApply` |
| Sitzungsfenster (eigener Prozess) | `lblSessionState`, `cmbZoom`, `optDisplay1` … `optDisplay4` (ab fünf Bildschirmen `cmbDisplay`), `btnCtrlAltDel`, `chkClipboard`, `btnFullscreen`, `btnDisconnect`; im Vollbild zusätzlich `btnMinimize` und bei eingeklappter Leiste `btnShowBar`; Anmeldung: `txtRemotePassword` bzw. `txtRemoteCode`, `btnLogin`, `btnCancel`; Fehler: `btnReconnect`, `btnRelay`, `btnClose`; unverschlüsselt: `btnInsecure`, `btnCancel`; anderer Schlüssel: `lblOldKey`, `lblNewKey`, `btnTrustKey`, `btnCancel`; Gerät noch nicht bekannt: `lblNewKey`, `btnSendPassword`, `btnCancel`; Windows-Sitzung wählen: `optSession<Nummer>`, `btnCancel`. Anmeldung und Rückfragen sind in den beiden folgenden Fenstern dieselben |
| Dateifenster (eigener Prozess) | `lblSessionState`, `chkHidden`, `btnDisconnect`; je Seite mit der Endung `Local` (dieser PC) oder `Remote` (Gerät): `txtPath…`, `btnUp…`, `btnHome…`, `btnNewFolder…`, `btnReload…`, `row…` (je Eintrag), `lblCount…`; `btnUpload`, `btnDownload`; Aufträge: `lblJobs`, `rowJob`, `btnCancelJob`, `btnClearJobs`; vorhandene Datei: `lblOverwritePath`, `chkOverwriteAll`, `btnReplace`, `btnSkip`, `btnCancelJob`; Löschen: `lblDeletePlace`, `lblDeleteNames`, `btnConfirmDelete`, `btnCancel`; Name: `txtName`, `btnOk`, `btnCancel`; Schließen während einer Übertragung: `btnLeave`, `btnCancel` |
| Terminalfenster (eigener Prozess) | `lblSessionState`, `paneTerminal`, `lblShellTitle`, `lblNotice`, `btnPaste`, `btnCopy`, `btnDisconnect`; mehrere Zeilen einfügen: `btnConfirmPaste`, `btnCancel`; Shell beendet: `lblMessageText`, `btnNewShell`, `btnClose` |
| Annahmefenster der Freigabe (eigener Prozess) | `lblHostPeer`, `lblHostPeerId`, `btnHostAccept`, `btnHostReject`, `btnHostClose` |
| Verbindung ist schon offen (`dlgAlreadyOpen`) | `lblAlreadyOpen`, `btnConnectAgain`, `btnShowOpen` (nur Windows), `btnCancel` |
| Geräte vom RustDesk-Server | `txtDeviceSearch`, `btnDeviceReload`, `chkDeviceAll`, `chkDeviceNew`, `lblDeviceCount`, `deviceItem:<RustDesk-ID>`, `txtDeviceFolder`, `chkDeviceSubfolders`, `lblDeviceNote`, `btnDeviceTake`, `btnDeviceSync`, `btnDeviceSettings` (nur ohne Einrichtung oder bei einem Fehler), `btnClose` |
| Aus Remote Manager übernehmen | `btnTakeoverOpen`, `txtTakeoverPath` (geladene Datei: `lblTakeoverSource`), `txtTakeoverPassword`, `chkTakeoverSettings` (beim ersten Start `chkTakeoverRemember`), `btnTakeover` |
| Anmeldung im Browser (Nextcloud, OneDrive) | `btnCopyLoginUrl` |
| Rückfrage | `lblConfirmText`, `btnYes`, `btnNo` |
| Meldung / Eingabe | `lblMessageText`, `btnOk` / `lblInputText`, `txtInput`, `btnOk`, `btnCancel` |
| Zugangsdaten: Quelle | `optCredLocal`, `optCredBitwarden`, `optCredPassbolt`, `lblCredSource`, `btnCredPick` |
| Passwortmanager | `btnPasswordManagers` (Menü „Mehr“); `txtBwProgram`, `btnBwBrowse`, `txtBwServer`, `lblBwStatus`, `btnBwStatus`, `btnBwLogin`, `chkBwRemember`; `txtPbProgram`, `btnPbBrowse`, `txtPbServer`, `lblPbKey`, `btnPbKeyImport`, `btnPbKeyRemove`, `cmbPbMfa`, `txtPbTotp`, `chkPbRemember`, `btnPbTest`, `lblPbStatus`; `btnPmSave`, `btnPmCancel` |
| Entsperren / Eintrag wählen | `lblPmReason`, `txtPmPassword`, `txtPmCode`, `chkPmRemember`, `lblPmError`, `btnOk`, `btnCancel` / `txtPmSearch`, `pmItem:<Id>`, `btnPmRefresh`, `btnOk`, `btnCancel` |
| RDP-Fenster (Anmeldung, Zertifikat, Server ohne NLA, Fehler, Leiste) | `txtRdpUser`, `txtRdpPassword`, `txtGatewayUser`, `txtGatewayPassword`, `btnLogin`, `btnCancel` / `chkRememberCert`, `btnTrust` / `btnNoNla` / `btnReconnect`, `btnClose` / `lblSessionState`, `cmbZoom`, `btnCtrlAltDel`, `btnFullscreen`, `btnMinimize`, `btnDisconnect` |
| Rückfragen bei RDP mit FreeRDP (nur Linux) | `txtRdpUser`, `txtRdpPassword`, `lblRdpText`, `lblRdpFingerprint`, `btnOk`, `btnCancel` |
| alle Dialoge | `lblDialogTitle` (Titel), Reiter `tab:<Name>` |

Gewählte Einträge (Listenzeile, Ordner, Reiter) tragen die Beschreibung „ausgewählt“. Getestet mit
[agent-desktop](https://github.com/vercel-labs/agent-desktop) an einem Test-Tresor: Zugangsdaten öffnen, Eintrag wählen,
„Löschen“, Rückfrage lesen, „Ja“, „Übernehmen“ – jeder Schritt per `Invoke`, ohne Zeitüberschreitung.

## Linux (KDE) installieren

Fertige Programme für x86_64 (glibc 2.35 oder neuer, z. B. Ubuntu 22.04, Debian 12, Fedora 36) liegen bei jedem Release:

```bash
tar -xzf RemoteManagerIntegriert-Linux-x86_64.tar.gz     # oder …-ohne-RustDesk-Linux-x86_64.tar.gz
./remote-manager-integriert/installieren.sh              # nach ~/.local, ohne root; startet auch direkt aus dem Ordner
```

Selbst bauen:

```bash
./build-linux.sh install
```

Braucht Rust (`curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh`) und einige Entwicklerpakete; fehlt etwas, nennt das Skript
den passenden Installationsbefehl. Beim ersten Mal baut es auch die Bild- und Tonbibliotheken für das RustDesk-Fenster.
Zur Laufzeit: FreeRDP (ohne läuft RDP im eingebauten Fenster), OpenSSH-Client, Konsole, optional `secret-tool`, unter Wayland XWayland – auch das sagt das Skript
(Kubuntu: `sudo apt install freerdp3-x11 openssh-client konsole libsecret-tools`).
Danach steht „Remote Manager Integriert“ im KDE-Startmenü. Die Fassung ohne RustDesk baut `./build-linux.sh install --ohne-rustdesk`.

Für „automatisch entsperren“ unter Plasma 6: in den KWallet-Einstellungen die Secret-Service-Schnittstelle aktivieren
(oder GNOME Keyring nutzen).

### RDP unter Linux

Startet FreeRDP 3 oder 2, oder das eingebaute Fenster (Auswahl „RDP mit …“). FreeRDP hat hier kein Terminal zum Nachfragen, deshalb fragt der Remote Manager:

- **Anmeldung:** wenn Benutzer oder Kennwort fehlen oder falsch sind. Die Eingabe gilt nur für diese Verbindung.
- **Geändertes Zertifikat:** mit Fingerabdruck. Windows erneuert sein Zertifikat etwa alle sechs Monate, dann kommt die Frage einmal.
- **Server ohne NLA** (z. B. Linux mit xrdp): Das Kennwort wird nicht mitgeschickt, man meldet sich auf dem Bildschirm des Servers an. Dauerhaft:
  Einstellung „Anmeldung auf Netzwerkebene (NLA)“ ausschalten.

Andere Fehler (nicht erreichbar, Konto gesperrt, Kennwort abgelaufen …) meldet er in Klartext. Testaufbau und Einzelheiten: [docs/RDP-LINUX.md](docs/RDP-LINUX.md).

Die Optionen kommen aus denselben Standard-Einstellungen wie unter Windows und werden in FreeRDP-Parameter übersetzt:
Zwischenablage `+clipboard`, Drucker `/printer`, Laufwerke `/drives`, Smartcards `/smartcard`, Ton `/sound` bzw. `/audio-mode`,
Mikrofon `/microphone`, Vollbild `/f`, Auflösung `/size`, Gateway `/gateway:g:` (FreeRDP 3) bzw. `/g:` (FreeRDP 2),
Zertifikat „Warnen“ = `/cert:tofu`, Verbindungsleiste `/floatbar`. „Inhalt skalieren“ ersetzt „Auflösung anpassen“, FreeRDP kann nur eines davon. Zusätzliche Parameter (z. B. `/scale:140`) unter Erweitert → „Zusätzliche FreeRDP-Parameter“.
Nur unter Windows wirksame Optionen (WebAuthn, Kamera, .rdp-Zeilen …) werden unter Linux ausgeblendet.

## Windows bauen

```bash
./build-windows-wsl.sh
```

Das läuft in WSL oder unter Linux (zig und `cargo-zigbuild`, kein Visual Studio); die nötigen Werkzeuge nennt [docs/KERN.md](docs/KERN.md) §5.
Ergebnis: `remote-manager-integriert.exe`, `-ssh.exe` und `-cli.exe` in `dist\windows` und ohne RustDesk in `dist\windows-ohne-rustdesk` (alle drei im selben
Ordner lassen; `./build-windows-wsl.sh mit` bzw. `ohne` baut nur eine Fassung).
Direkt unter Windows lässt sich diese Fassung nicht mehr bauen: Der Sitzungskern braucht C-Bibliotheken, die das Skript selbst übersetzt.
Danach erzeugt `build-installer.ps1` unter Windows beide Setups und `dist\SHA256SUMS`. Nach Änderungen an
`Cargo.lock` vorher `python3 tools/licenses.py` ausführen (Lizenztexte der einkompilierten Bibliotheken).
Beides zusammen erledigt auf GitHub der Ablauf `Setups` (`.github/workflows/setups.yml`) für Zweige `release/…`, siehe [docs/KERN.md](docs/KERN.md) §5.
`build.rs` bettet das Programmsymbol als `.res` ein (liest das lld aus zig).

## Tests

```bash
cargo test                                   # Tresor, XML, Merge, Ordner, RDP/FreeRDP, Import, SSH-Helfer mit SSH_ASKPASS,
                                             # Abgleich zweier Rechner: Nextcloud gegen tools/mock_nextcloud.py, OneDrive als
                                             # Ordner und gegen tools/mock_onedrive.py (Simulatoren brauchen Python),
                                             # Oberfläche: Dialoggrößen, Kontraste, Maus und Tastatur, Sonderzeichen,
                                             # Bitwarden/Passbolt gegen tools/mock_bw.py und tools/mock_passbolt.py,
                                             # RustDesk: Server gegen tools/mock_rustdesk.py, Client als Platzhalterprogramm
cargo test --no-default-features --features rdp,mcp   # dasselbe für die Fassung ohne RustDesk
RM_REQUIRE_SIM=1 cargo test --test rustdesk  # wie oben, aber fehlendes Python ist ein Fehler statt „übersprungen“
RM_COMPAT_VAULT=<vault.rmv> RM_COMPAT_PW=<pw> cargo test --test compat   # Übernahme aus einem Test-Tresor des Remote Managers
                                             # ohne RustDesk (liest ihn nur)
RM_RDP_LIVE=1 cargo test --test rdp_live     # Windows: echter mstsc-Start gegen 192.0.2.10
RM_WRITE_ICON=1 cargo test --test icon      # packaging/remote-manager-integriert.png nach Änderungen an src/icon.rs neu schreiben
```

Tests des Sitzungskerns (`cargo test --features selbsttest` in `kern/`), des RDP-Fensters (`cargo test` in `rdp/`) und der Fenster gegen einen eigenen Testaufbau: [docs/KERN.md](docs/KERN.md) §7.

## Aufbau

- `src/lib.rs` (`rmcore`): `vault` (Verschlüsselung), `xml` (Format des Tresorinhalts), `model`, `options` (Standard-Einstellungen),
  `rdp` (.rdp für mstsc / Parameter für FreeRDP), `launch` (Start, Aufräumen), `platform` (DPAPI, Anmeldeinformationen, Secret Service),
  `sshpkg` (Übergabe an den SSH-Helfer), `mremote` (Import aus mRemoteNG – ohne Kennwörter),
  `sync` + `merge` (Abgleich mit einem Ziel), `remote` (Schnittstelle eines Ziels), `nextcloud`, `onedrive`, `http` (curl),
  `update` (Updates aus den GitHub-Releases, [docs/UPDATE.md](docs/UPDATE.md)), `session` und `rdpsession` (Angaben zusammenstellen, Start der Sitzungsfenster), `offen` (welche Fenster offen sind), `rustdesk` (Start des installierten Clients), `host` (Freigabe dieses PCs), `rdserver` (Geräteliste und Adressbücher), `takeover` (Übernahme aus dem Remote Manager),
  `secrets` (App-Passwort/Refresh-Token, Passwortmanager-Geheimnisse im Systemspeicher), `pm` (Bitwarden/Passbolt über ihre CLIs)
- `src/main.rs`, `app.rs`, `view.rs`, `dialogs.rs`, `rdui.rs`, `pmui.rs`, `updateui.rs`, `widgets.rs`: Oberfläche (egui); `sessionui.rs` und `rdpwin.rs`: Sitzungsfenster für RustDesk und RDP, gemeinsamer Teil in `fernbild.rs`; `dateien.rs` und `terminal.rs`: Datei- und Terminalfenster, Anmeldung dazu in `anmeldung.rs`; `share.rs`, `hostrun.rs`, `hostwin.rs`: Freigabe dieses PCs; `askpass.rs`: SSH_ASKPASS-Modus
- `src/fassung.rs`: welche Module enthalten sind ([docs/MODULE.md](docs/MODULE.md))
- `src/ki/`, `kisitzung.rs` mit `kisitzung/`, `kibild.rs`, `kiui.rs`, `kiblick.rs`: Claude-Zugriff mit MCP-Server, siehe [docs/CLAUDE-ZUGRIFF.md](docs/CLAUDE-ZUGRIFF.md)
- `src/icon.rs`: Programmsymbol (gezeichnet; Fenster, EXE über `build.rs`, Linux-Startmenü über `packaging/remote-manager-integriert.png`)
- `src/bin/remote-manager-integriert-ssh.rs`: SSH-Helfer im Terminal
- `kern/`: eingebauter RustDesk-Kern (steuern und diesen PC freigeben), siehe [docs/KERN.md](docs/KERN.md); neue RustDesk-Version einbinden: dort §6

## Lizenz

Dieses Programm steht unter der [GNU Affero General Public License, Version 3](LICENSE), weil es Quellcode von
[RustDesk](https://github.com/rustdesk/rustdesk) enthält (AGPL-3.0, Copyright Purslane Ltd. und Mitwirkende). Übernommen ist der Stand aus
[`kern/STAND`](kern/STAND), unsere Änderungen daran liegen einzeln in `kern/patches`. Wer das Programm weitergibt, muss den vollständigen Quellcode
dazu anbieten. Die Lizenzen aller einkompilierten Bibliotheken stehen in [`packaging/licenses`](packaging/licenses), für die Fassung ohne RustDesk in [`packaging/licenses-ohne-rustdesk`](packaging/licenses-ohne-rustdesk).

Das eingebaute RDP-Fenster nutzt [IronRDP](https://github.com/Devolutions/IronRDP) (MIT oder Apache-2.0, Copyright Devolutions Inc. und
Mitwirkende); zwei geänderte Pakete liegen mit ihren Lizenzen in `rdp/`, die Änderungen einzeln in `rdp/patches`.

„RustDesk“ und andere Namen sind Marken ihrer Inhaber und werden hier nur genannt, um die Verbindungsart zu beschreiben.
