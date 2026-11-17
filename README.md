# Remote Manager – Rust-Version (Windows + Linux/KDE)

Gleicher Funktionsumfang wie die Windows-Version (C#), aber plattformübergreifend:
RDP- und SSH-Verbindungen samt Zugangsdaten in einem verschlüsselten Tresor verwalten und **echte** Sitzungen starten.

| | Windows | Linux (KDE) |
|---|---|---|
| RDP | `mstsc` (wie die C#-Version, ohne Sicherheitswarnung über Default.rdp) | FreeRDP (`xfreerdp3`/`xfreerdp`), Kennwort per `/from-stdin` (nicht in der Prozessliste) |
| SSH | OpenSSH im Windows Terminal | OpenSSH in Konsole (neuer Tab), sonst x-terminal-emulator/gnome-terminal/xterm |
| Kennwort/Passphrase | SSH_ASKPASS, je höchstens einmal | SSH_ASKPASS, je höchstens einmal |
| Automatisch entsperren | DPAPI (Windows-Konto) | Secret Service – KWallet / GNOME Keyring (`secret-tool`) |
| Ablage | `%APPDATA%\RemoteManager\vault.rmv` | `~/.config/remote-manager/vault.rmv` |

**Der Tresor ist mit der C#-Version kompatibel** (geprüft in beide Richtungen: C# → Rust → C# → Rust).
Unter Windows teilen sich beide auch die Einzelinstanz (Mutex `Local\RemoteManager-<id>` wie in der C#-Version): Läuft die
C#-Version schon, meldet die Rust-Version das; ein zweiter Start – egal welcher Version – holt das laufende Fenster nach vorn.
Sonst würden sich zwei gleichzeitig geöffnete Programme gegenseitig Änderungen überschreiben.

## Ordner mit Unterordnern

Links steht der Ordnerbaum (z. B. „Firma Muster“ → „Domaincontroller“, „Fileserver“), rechts die Verbindungen des gewählten
Ordners samt Unterordnern; die Suche durchsucht immer alles. Ordner anlegen über „Neuer Ordner“ oder Rechtsklick im Baum
(Unterordner, umbenennen/verschieben, löschen – nur leere). Verbindungen per Rechtsklick → „Verschieben nach“.
Intern ist der Ordner ein Pfad wie `Firma Muster / Domaincontroller`.

## Nextcloud – überall dieselben Verbindungen

„Mehr → Nextcloud verbinden“: Adresse eingeben, im Browser anmelden (Nextcloud Login Flow – die Nextcloud erzeugt ein eigenes
App-Passwort, dein Nextcloud-Kennwort tippst du nur auf der Nextcloud-Seite). Danach wird der Tresor abgeglichen: nach dem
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
- Verknüpfte Schlüsseldateien lassen sich mit „In den Tresor übernehmen“ (Zugangsdaten) bzw. beim Verbinden in den Tresor holen –
  dann sind sie auf allen Rechnern verfügbar.

Gleiches Format und gleiche Regeln wie die C#-Version: [docs/SYNC.md](docs/SYNC.md).

## Linux (KDE) bauen und installieren

```bash
./build-linux.sh install
```

Braucht Rust (`curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh`) und einen C-Linker (`gcc`).
Zur Laufzeit: FreeRDP, OpenSSH-Client, Konsole, optional `secret-tool` – das Skript sagt, was fehlt
(Kubuntu: `sudo apt install freerdp3-x11 openssh-client konsole libsecret-tools`).
Danach steht „Remote Manager“ im KDE-Startmenü.

Für „automatisch entsperren“ unter Plasma 6: in den KWallet-Einstellungen die Secret-Service-Schnittstelle aktivieren
(oder GNOME Keyring nutzen).

### RDP-Optionen unter Linux

Die Optionen kommen aus denselben Standard-Einstellungen wie unter Windows und werden in FreeRDP-Parameter übersetzt:
Zwischenablage `+clipboard`, Drucker `/printer`, Laufwerke `/drives`, Smartcards `/smartcard`, Ton `/sound` bzw. `/audio-mode`,
Mikrofon `/microphone`, Vollbild `/f`, Auflösung `/size`, Gateway `/gateway:g:` (FreeRDP 3) bzw. `/g:` (FreeRDP 2),
Zertifikat „Warnen“ = `/cert:tofu`. Zusätzliche Parameter (z. B. `/scale:140`) unter Erweitert → „Zusätzliche FreeRDP-Parameter“.
Nur unter Windows wirksame Optionen (WebAuthn, Kamera, .rdp-Zeilen …) werden unter Linux ausgeblendet.

## Windows bauen

```bat
build-windows.cmd
```

Ergebnis: `dist\windows\remote-manager.exe` + `remote-manager-ssh.exe` (beide im selben Ordner lassen).

Hinweis zur Toolchain: Ohne Visual Studio nutzt rustup die GNU-Toolchain. Deren `dlltool` braucht einen MinGW-Assembler,
der dort fehlt; außerdem verträgt GNU-ld keine LLVM-Importbibliotheken mehrerer Crates für dieselbe DLL (Absturz).
Darum baut das Skript zuerst `tools\dlltool-shim` (Importbibliotheken per `lld-link /lib`, Linken per `rust-lld`)
und setzt `RUSTFLAGS` entsprechend. Mit der MSVC-Toolchain genügt `cargo build --release`.
`build.rs` bettet das Programmsymbol als `.res` ein (liest lld bzw. link.exe; mit GNU-ld ohne Shim fehlt nur das Symbol).

## Tests

```bash
cargo test                                   # Tresor, XML, Merge, Ordner, RDP/FreeRDP, Import, SSH-Helfer mit SSH_ASKPASS,
                                             # Nextcloud-Abgleich zweier Rechner gegen tools/mock_nextcloud.py (braucht Python)
RM_COMPAT_VAULT=<vault.rmv> RM_COMPAT_PW=<pw> cargo test --test compat   # mit einem Tresor der C#-Version (ändert ihn!)
RM_RDP_LIVE=1 cargo test --test rdp_live     # Windows: echter mstsc-Start gegen 192.0.2.10
RM_CSHARP_TOOL=C:\Pfad\zu\SyncTool.exe cargo test --test interop
                                             # Kreuztest mit der C#-Version: Tresordatei hin und zurück + Abgleich
                                             # Rust-Rechner ↔ C#-Rechner über den Simulator (SyncTool baut tests\run-tests.cmd)
RM_NC_REAL=https://nc.example.de RM_CSHARP_TOOL=… cargo test --release --test interop
                                             # derselbe Abgleich gegen eine echte Nextcloud (Anmeldung im Browser,
                                             # Testdatei unter RemoteManager-Test/…); RM_NC_LOGIN_FROM=<ordner>|<tresor>
                                             # übernimmt die Anmeldung eines früheren Laufs
RM_WRITE_ICON=1 cargo test --test icon      # packaging/remote-manager.png nach Änderungen an src/icon.rs neu schreiben
```

(Unter Windows mit der GNU-Toolchain dieselben `RUSTFLAGS` wie in `build-windows.cmd` setzen.)

## Aufbau

- `src/lib.rs` (`rmcore`): `vault` (Verschlüsselung), `xml` (.NET-kompatibles Format), `model`, `options` (Standard-Einstellungen),
  `rdp` (.rdp für mstsc / Parameter für FreeRDP), `launch` (Start, Aufräumen), `platform` (DPAPI, Anmeldeinformationen, Secret Service),
  `sshpkg` (Übergabe an den SSH-Helfer), `mremote` (Import aus mRemoteNG – ohne Kennwörter)
- `src/main.rs`, `app.rs`, `dialogs.rs`, `widgets.rs`: Oberfläche (egui); `askpass.rs`: SSH_ASKPASS-Modus
- `src/icon.rs`: Programmsymbol (gezeichnet; Fenster, EXE über `build.rs`, Linux-Startmenü über `packaging/remote-manager.png`)
- `src/bin/remote-manager-ssh.rs`: SSH-Helfer im Terminal
